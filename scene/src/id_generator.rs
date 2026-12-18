//! The id spaces of the scene objects, one per object kind, and a generator of ids for types
//! outside the scene.
//!
//! Ids are generated in the clients, because objects are created there. The renderer prefers dense
//! ids, so it can keep its data in plain vectors, and a released id is reused first (ADR 0040).

use std::marker::PhantomData;

use parking_lot::Mutex;

use crate::object_kinds::{OBJECT_KINDS, TaggedId};
use crate::{Id, Object};

/// One generator per object kind, indexed by [`Object::INDEX`].
///
/// One lock for all kinds, because every task that creates objects and the lifetime processor that
/// releases them share these id spaces.
static GENERATORS: Mutex<[Generator; OBJECT_KINDS]> =
    Mutex::new([const { Generator::new() }; OBJECT_KINDS]);

pub fn acquire<T: Object>() -> Id<T> {
    Id::from_index(GENERATORS.lock()[T::INDEX].acquire())
}

/// Return the ids of ended or discarded objects, so later objects can reuse them. The lifetime
/// processor calls this once per scene change batch, after resolving it (ADR 0040).
pub(crate) fn release_all(ended: &[TaggedId]) {
    if ended.is_empty() {
        return;
    }

    let mut generators = GENERATORS.lock();
    for id in ended {
        generators[id.kind].release(id.index);
    }
}

/// Marks a type outside the scene whose ids an [`IdGenerator`] hands out.
///
/// The scene's object kinds never implement it, and the orphan rule keeps other crates from
/// implementing it for them, so no generator can hand out an id that a scene object owns.
pub trait IdSpace {}

/// Hands out dense ids of a type outside the scene, reusing released ids first.
///
/// It lets an owner outside the scene index plain vectors by its ids, as the renderer does by the
/// ids of scene objects. The owner releases an id once nothing refers to it any more.
#[derive(Debug)]
pub struct IdGenerator<T: IdSpace> {
    generator: Generator,
    space: PhantomData<fn() -> T>,
}

impl<T: IdSpace> IdGenerator<T> {
    /// Creates a generator whose first id is 0.
    pub const fn new() -> Self {
        Self {
            generator: Generator::new(),
            space: PhantomData,
        }
    }

    /// Hands out a released id if there is one, and the next unused id otherwise.
    pub fn acquire(&mut self) -> Id<T> {
        Id::from_index(self.generator.acquire())
    }

    /// Returns `id` for reuse. Releasing an id twice hands it to two owners.
    pub fn release(&mut self, id: Id<T>) {
        self.generator.release(id.index());
    }
}

impl<T: IdSpace> Default for IdGenerator<T> {
    fn default() -> Self {
        Self::new()
    }
}

/// Hands out the dense indices of one object type's ids, reusing released ones first.
#[derive(Debug)]
struct Generator {
    next_index: u32,
    free_list: Vec<u32>,
}

impl Generator {
    const fn new() -> Self {
        Self {
            next_index: 0,
            free_list: Vec::new(),
        }
    }

    fn acquire(&mut self) -> u32 {
        if let Some(free) = self.free_list.pop() {
            return free;
        }

        let index = self.next_index;
        self.next_index += 1;
        index
    }

    fn release(&mut self, index: u32) {
        assert!(
            index < self.next_index,
            "Released id {index} was never handed out"
        );
        self.free_list.push(index);
    }
}
