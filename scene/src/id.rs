use std::{fmt, hash, marker::PhantomData};

use crate::{Handle, Object};

/// The identifier of a scene object of type `T`, which also indexes the renderer's tables of that
/// type.
///
/// Every object type has its own id space, which the type parameter keeps apart. Within it, ids
/// start at 0 and the id generator reuses the ids of ended objects, so they stay dense. That makes
/// them optimal as storage indices and allows them to be small (`u32`).
///
/// An object's value refers to other objects by their ids. An id does not keep its object alive by
/// itself. Once the referring object is submitted, the lifetime processor counts the reference for
/// as long as that object lives (ADR 0040). Until then, the id is valid only until the task's next
/// submission. Its handle may drop earlier, because the processor ends an object only if its count
/// is still zero at the end of a scene change batch.
///
/// A type outside the scene, such as a layout item, gets dense ids of its own from an
/// [`IdGenerator`](crate::id_generator::IdGenerator). The lifetime processor does not count them,
/// so their owner releases them.
pub struct Id<T> {
    index: u32,
    object: PhantomData<fn() -> T>,
}

impl<T> Id<T> {
    pub fn to_usize(self) -> usize {
        self.index as _
    }

    pub(crate) fn from_index(index: u32) -> Self {
        Self {
            index,
            object: PhantomData,
        }
    }

    pub(crate) fn index(self) -> u32 {
        self.index
    }
}

impl<T: Object> From<&Handle<T>> for Id<T> {
    fn from(handle: &Handle<T>) -> Self {
        handle.id()
    }
}

// The traits are implemented by hand, because derives would require them of `T` as well.

impl<T> Clone for Id<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Id<T> {}

impl<T> PartialEq for Id<T> {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index
    }
}

impl<T> Eq for Id<T> {}

impl<T> hash::Hash for Id<T> {
    fn hash<H: hash::Hasher>(&self, state: &mut H) {
        self.index.hash(state);
    }
}

impl<T> fmt::Debug for Id<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_tuple("Id").field(&self.index).finish()
    }
}
