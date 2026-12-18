use std::mem;

use crate::{Change, Handle, Id, Object, current_queue, id_generator};

/// Owns an acquired id whose object is not submitted yet, so the id cannot leak (ADR 0052).
///
/// It lets a value refer to an object before the object exists. For example, a control creates its
/// visuals in its constructor, but its location only at its first placement, when the location's
/// parent and position are known. The visuals refer to the reserved location id from the start,
/// and the location is submitted later.
///
/// The object must be submitted in the same scene change batch in which values start to refer to
/// it. A reserved id dropped unsubmitted returns to the id generator. It is not `Clone`, because
/// two owners would submit or discard the same id twice.
#[derive(Debug)]
pub struct ReservedId<T: Object> {
    id: Id<T>,
}

impl<T: Object> ReservedId<T> {
    /// Acquires an id for an object that is submitted later.
    #[expect(
        clippy::new_without_default,
        reason = "A `Default` would hide that it acquires an id from the shared id generator."
    )]
    pub fn new() -> Self {
        Self {
            id: id_generator::acquire(),
        }
    }

    /// Returns the id, which values can refer to before its object is submitted.
    pub fn id(&self) -> Id<T> {
        self.id
    }

    /// Submits `value` as the object of the reserved id, and returns the handle that owns it.
    pub fn submit(self, value: T) -> Handle<T> {
        let id = self.id;
        // The handle owns the id from now on, so the discard in `drop` must not run.
        mem::forget(self);
        Handle::create(id, value)
    }
}

impl<T: Object> Drop for ReservedId<T> {
    /// The discard goes through the same queue as a handle's release, so the lifetime processor
    /// sees it in order with the changes that referred to the id.
    fn drop(&mut self) {
        current_queue::send(T::scene_change(Change::Discard(self.id)));
    }
}
