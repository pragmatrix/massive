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
/// A value may also refer to the id of a [`ReservedId`](crate::ReservedId) whose object is created
/// later in the same scene change batch. At its end, every such object must exist, or nothing may
/// refer to it any more. A reserved id dropped unsubmitted returns to the id generator without a
/// delete, because the renderer never received its object (ADR 0052).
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
    ///
    /// The released ids return to the id generator in one call, so the batch takes the generator's
    /// lock, which every task that creates objects shares, only once.
    pub fn resolve(&mut self, changes: Vec<SceneChange>) -> Vec<RenderSceneChange> {
        let resolved = self.resolve_batch(changes);
        id_generator::release_all(&resolved.released_ids);
        resolved.render_changes
    }

    /// Resolves one scene change batch and returns the ids it releases, so a test can check them
    /// without racing other test threads on the shared id generator.
    fn resolve_batch(&mut self, changes: Vec<SceneChange>) -> ResolvedBatch {
        // Most changes resolve into one render change, so the scene change batch's length is a good
        // first capacity.
        let mut resolution = Resolution {
            render_changes: Vec::with_capacity(changes.len()),
            unreferenced: Vec::new(),
            pending_creates: Vec::new(),
            discarded: Vec::new(),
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

        let mut released_ids = self.end_unreferenced(&mut resolution);
        self.assert_referenced_ids_exist(&resolution);
        released_ids.append(&mut resolution.discarded);
        ResolvedBatch {
            render_changes: resolution.render_changes,
            released_ids,
        }
    }

    fn resolve_change<T: Object>(&mut self, change: Change<T>, resolution: &mut Resolution) {
        match change {
            Change::Create(id, value) => {
                let references = value.references();
                self.retain_all(references, resolution);
                self.tables[T::INDEX].create(id.index(), references);
                resolution.emit(T::render_change(RenderChange::Create(id, value)));
            }
            Change::Update(id, value) => {
                self.update_references(id, &value, resolution);
                resolution.emit(T::render_change(RenderChange::Update(id, value)));
            }
            Change::Release(id) => self.release_all([id.into()], resolution),
            // A discarded object was never created, so no handle holds a count to release.
            Change::Discard(id) => resolution.discarded.push(id.into()),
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
            self.retain_all(references, resolution);
            self.release_all(previous.iter(), resolution);
        }
    }

    /// Counts references, and notes every object referred to before its create, so the end of the
    /// scene change batch can check that it was created.
    fn retain_all(&mut self, references: References, resolution: &mut Resolution) {
        for reference in references.iter() {
            let table = &mut self.tables[reference.kind];
            if !table.is_alive(reference.index) {
                resolution.pending_creates.push(reference);
            }
            table.counts.retain(reference.index);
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
    /// with what only it kept alive, and return their ids.
    ///
    /// Nothing can refer to an object again once the scene change batch has been read, so what an
    /// ended object referred to ends right away when its count reaches zero. A worklist instead of
    /// recursion, because a chain of locations can be arbitrarily long.
    fn end_unreferenced(&mut self, resolution: &mut Resolution) -> Vec<TaggedId> {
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
        ended
    }

    /// Checks that no live object refers to an object that does not exist, because the renderer
    /// never received it.
    ///
    /// The check runs after the unreferenced objects ended, because an object created and dropped
    /// in the same scene change batch still refers to a discarded id until it ends.
    fn assert_referenced_ids_exist(&self, resolution: &Resolution) {
        for &id in &resolution.discarded {
            let table = &self.tables[id.kind];
            assert!(
                !table.is_alive(id.index),
                "Discarded object {id:?} was created"
            );
            assert!(
                !table.counts.is_referenced(id.index),
                "Discarded object {id:?} is still referred to"
            );
        }
        for &id in &resolution.pending_creates {
            let table = &self.tables[id.kind];
            assert!(
                table.is_alive(id.index) || !table.counts.is_referenced(id.index),
                "Object {id:?} is referred to but was never created"
            );
        }
    }
}

/// The outcome of one scene change batch: the changes the renderer applies, and the ids of the
/// objects that ended or were discarded, which return to the id generator.
#[derive(Debug)]
struct ResolvedBatch {
    render_changes: Vec<RenderSceneChange>,
    released_ids: Vec<TaggedId>,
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
    /// Starts a new object, whose count adds one for its handle to the references that values made
    /// to it earlier in the scene change batch.
    fn create(&mut self, index: u32, references: References) {
        assert!(
            !self.is_alive(index),
            "Created object {index} is already alive"
        );
        self.counts.retain(index);
        self.references.set(index, references);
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
    /// Objects that values referred to before their create, which must exist at the end of the
    /// scene change batch unless nothing refers to them any more. An object may be noted twice.
    pending_creates: Vec<TaggedId>,
    /// The ids of reserved ids dropped unsubmitted, which return to the id generator.
    discarded: Vec<TaggedId>,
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
    /// Adds one reference. An object can be referred to before its create in the same scene change
    /// batch, so its count may start before the object does.
    fn retain(&mut self, index: u32) {
        let index = index as usize;
        if index >= self.0.len() {
            self.0.resize(index + 1, 0);
        }
        self.0[index] += 1;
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
    use crate::object_kinds::TaggedId;
    use crate::prelude::{Submit, identity_location};
    use crate::{
        Location, LocationSpace, RenderChange, RenderObjectChange, RenderSceneChange, ReservedId,
        Transform, Visual,
    };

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

    /// A visual may refer to a reserved location that is submitted later in the same scene change
    /// batch. Its reference counts from then on, so the location outlives its own handle while the
    /// visual lives.
    #[test]
    fn a_visual_may_refer_to_a_location_created_later_in_the_batch() {
        with_test_queue(|| {
            let mut processor = LifetimeProcessor::default();
            let transform = Transform::IDENTITY.submit();
            let reserved = ReservedId::<Location>::new();
            let visual = Visual::new(reserved.id(), Vec::new()).submit();
            let location = reserved.submit(Location::new(LocationSpace::World, &transform));
            processor.resolve(take_changes());

            drop(location);
            let deleted = deletes(processor.resolve(take_changes()));
            assert!(
                deleted.is_empty(),
                "the visual's location ended: {deleted:?}"
            );

            drop(visual);
            let mut deleted = deletes(processor.resolve(take_changes()));
            deleted.sort();
            assert_eq!(deleted, ["location", "visual"]);
        });
    }

    /// A reserved id dropped unsubmitted returns to the id generator without a delete, because the
    /// renderer never received its object.
    #[test]
    fn a_dropped_reserved_id_returns_without_a_delete() {
        with_test_queue(|| {
            let reserved = ReservedId::<Location>::new();
            let location_id = reserved.id();
            drop(reserved);

            let resolved = LifetimeProcessor::default().resolve_batch(take_changes());
            let deleted = deletes(resolved.render_changes);
            assert!(
                deleted.is_empty(),
                "a discarded id was deleted: {deleted:?}"
            );
            assert_eq!(resolved.released_ids, [TaggedId::from(location_id)]);
        });
    }

    /// A visual that refers to a reserved location and drops in the same scene change batch ends
    /// before the discarded location is checked, so both ids return and only the visual is deleted.
    #[test]
    fn a_reserved_id_dropped_with_its_visual_returns_both_ids() {
        with_test_queue(|| {
            let reserved = ReservedId::<Location>::new();
            let visual = Visual::new(reserved.id(), Vec::new()).submit();
            let mut expected_ids = vec![TaggedId::from(visual.id()), reserved.id().into()];
            drop((visual, reserved));

            let mut resolved = LifetimeProcessor::default().resolve_batch(take_changes());
            assert_eq!(deletes(resolved.render_changes), ["visual"]);
            expected_ids.sort_by_key(|id| (id.kind, id.index));
            resolved.released_ids.sort_by_key(|id| (id.kind, id.index));
            assert_eq!(resolved.released_ids, expected_ids);
        });
    }

    /// A live visual that refers to a discarded id would refer to an object the renderer never
    /// received.
    #[test]
    #[should_panic(expected = "is still referred to")]
    fn a_live_visual_referring_to_a_discarded_id_panics() {
        with_test_queue(|| {
            let reserved = ReservedId::<Location>::new();
            let _visual = Visual::new(reserved.id(), Vec::new()).submit();
            drop(reserved);
            LifetimeProcessor::default().resolve(take_changes());
        });
    }

    /// A reserved id must be submitted in the scene change batch in which a live visual starts to
    /// refer to it.
    #[test]
    #[should_panic(expected = "was never created")]
    fn a_live_visual_referring_to_an_id_never_created_panics() {
        with_test_queue(|| {
            let reserved = ReservedId::<Location>::new();
            let _visual = Visual::new(reserved.id(), Vec::new()).submit();
            LifetimeProcessor::default().resolve(take_changes());
            drop(reserved);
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
