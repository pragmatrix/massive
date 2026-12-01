//! The scene-free model of the structural animator (ADR 0048).
//!
//! It knows each managed location's parent, its local target, and the absolute transform it
//! presents, and it decides how these animate. The animator.s scene structure owns the scene handles
//! and writes the local transforms this model produces.

use std::collections::{HashMap, HashSet};
use std::fmt::Debug;
use std::hash::Hash;
use std::mem;

use massive_animation::{Animated, AnimationAllocator, AnimationProgress};
use massive_geometry::Transform;

use crate::policy::constants::structural_animation;

/// Every managed location in one flat table, keyed by `K`.
///
/// Absolute means relative to the space the root nodes hang in. The desktop has one root node, its
/// own location in world space, and a node is re-parented only under another managed node.
#[derive(Debug)]
pub struct Structure<K> {
    nodes: HashMap<K, Node<K>>,
}

/// An operation a presenter queued. A flush applies the operations of one transaction in order.
#[derive(Debug)]
pub enum Op<K> {
    Insert {
        id: K,
        /// `None` for a root node.
        parent: Option<K>,
    },
    /// Removes the location and every location still below it. A location below can outlive its
    /// parent, such as a project kept for its header's fade-out when its parent matrix is cleared,
    /// and its own removal arrives later and finds nothing.
    Remove(K),
    SetParent {
        id: K,
        parent: K,
    },
    /// Shows a location at `local` relative to its parent before its first target arrives, so that
    /// the first target animates from there.
    ShowAt {
        id: K,
        local: Transform,
    },
    SetTarget {
        id: K,
        target: Transform,
        animate: bool,
    },
}

#[derive(Debug)]
struct Node<K> {
    /// `None` for a root node.
    parent: Option<K>,
    state: NodeState,
}

/// How far a node got toward being shown.
#[derive(Debug)]
enum NodeState {
    /// The node waits for its first target.
    Untargeted,
    /// The node has a target relative to its parent, but an ancestor has none yet, so the node has
    /// no absolute target and is not shown.
    Targeted(Transform),
    /// The node is shown and moves toward the absolute target its local target makes.
    Shown {
        local_target: Transform,
        /// The absolute transform shown now.
        presented: Animated<Transform>,
    },
}

impl NodeState {
    fn local_target(&self) -> Option<Transform> {
        match self {
            Self::Untargeted => None,
            Self::Targeted(local_target) | Self::Shown { local_target, .. } => Some(*local_target),
        }
    }
}

/// What the operations of one flush ask the retargeting for, beyond the nodes' targets.
#[derive(Debug)]
struct FlushRequests<K> {
    snaps: HashMap<K, Snap>,
    /// The absolute transforms that nodes not shown yet start their first animation from.
    starts: HashMap<K, Transform>,
}

/// How far a non-animated target snaps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Snap {
    /// The node and every descendant snap to their targets, such as on a window resize.
    Subtree,
    /// Only the node snaps. A first target snaps only its own node, so that content re-parented
    /// into a new matrix keeps animating from where it is shown.
    Node,
}

impl<K> Default for Structure<K> {
    fn default() -> Self {
        Self {
            nodes: HashMap::new(),
        }
    }
}

impl<K: Copy + Eq + Hash + Debug> Structure<K> {
    /// Applies the operations of one transaction in order, then retargets every node once.
    ///
    /// Retargeting after all operations lets a parent and a child that change together move
    /// directly to their final targets, without an intermediate blend toward a mix of old and new
    /// targets.
    pub fn flush(
        &mut self,
        ops: impl IntoIterator<Item = Op<K>>,
        context: &mut dyn AnimationAllocator,
    ) {
        let requests = self.apply_ops(ops);
        self.retarget(requests, context);
    }

    /// Advances every node to `progress` and calls `write` with the local transform each shown
    /// node needs in the scene to present its absolute transform under its parent.
    ///
    /// A node that is settled under a settled parent gets its exact local target, so that it
    /// carries no rounding from the inversion.
    pub fn apply(&mut self, progress: AnimationProgress, mut write: impl FnMut(K, Transform)) {
        for node in self.nodes.values_mut() {
            if let NodeState::Shown { presented, .. } = &mut node.state {
                presented.proceed_with(progress);
            }
        }

        for (&id, node) in &self.nodes {
            let NodeState::Shown {
                local_target,
                presented,
            } = &node.state
            else {
                continue;
            };
            let parent = node.parent.map(|parent| self.presented(parent));
            let settled =
                !presented.is_animating() && parent.is_none_or(|parent| !parent.is_animating());
            let local = match (settled, parent) {
                (true, _) => *local_target,
                (false, None) => *presented.latest(),
                (false, Some(parent)) => parent.latest().inverse() * *presented.latest(),
            };
            write(id, local);
        }
    }

    /// Applies `ops` in order and returns what they ask the retargeting for.
    fn apply_ops(&mut self, ops: impl IntoIterator<Item = Op<K>>) -> FlushRequests<K> {
        let mut requests = FlushRequests {
            snaps: HashMap::new(),
            starts: HashMap::new(),
        };
        for op in ops {
            match op {
                Op::Insert { id, parent } => {
                    let node = Node {
                        parent,
                        state: NodeState::Untargeted,
                    };
                    let previous = self.nodes.insert(id, node);
                    assert!(previous.is_none(), "location {id:?} is inserted twice");
                }
                Op::Remove(id) => {
                    for removed in self.remove_subtree(id) {
                        requests.snaps.remove(&removed);
                        requests.starts.remove(&removed);
                    }
                }
                // The presented transform is absolute, so the node stays where it is shown.
                Op::SetParent { id, parent } => self.node_mut(id).parent = Some(parent),
                Op::ShowAt { id, local } => {
                    let node = self.node(id);
                    assert!(
                        !matches!(node.state, NodeState::Shown { .. }),
                        "location {id:?} is shown at a start only before it is shown"
                    );
                    let start = match node.parent {
                        Some(parent) => *self.presented(parent).latest() * local,
                        None => local,
                    };
                    requests.starts.insert(id, start);
                }
                Op::SetTarget {
                    id,
                    target,
                    animate,
                } => {
                    let state = &mut self.node_mut(id).state;
                    let snap = match state {
                        NodeState::Shown { local_target, .. } => {
                            *local_target = target;
                            Snap::Subtree
                        }
                        NodeState::Untargeted | NodeState::Targeted(_) => {
                            *state = NodeState::Targeted(target);
                            Snap::Node
                        }
                    };
                    if !animate {
                        requests.snaps.insert(id, snap);
                    }
                }
            }
        }
        for (id, node) in &self.nodes {
            if let Some(parent) = node.parent {
                assert!(
                    self.nodes.contains_key(&parent),
                    "location {id:?} hangs under {parent:?}, which is not managed"
                );
            }
        }
        requests
    }

    /// Moves every node whose target and ancestor targets are known toward its absolute target,
    /// parents before children.
    ///
    /// A node shown for the first time starts in its parent's presented frame, so that it rides
    /// along with a parent that still animates, and appears at its target under a settled one.
    fn retarget(&mut self, mut requests: FlushRequests<K>, context: &mut dyn AnimationAllocator) {
        let mut absolute_targets: HashMap<K, Transform> = HashMap::new();
        let mut snapped_subtrees: HashSet<K> = HashSet::new();

        for id in self.top_down() {
            let node = &self.nodes[&id];
            let Some(local_target) = node.state.local_target() else {
                continue;
            };
            let (absolute_target, start, parent_snaps) = match node.parent {
                None => (local_target, local_target, false),
                Some(parent) => {
                    let Some(&parent_target) = absolute_targets.get(&parent) else {
                        continue;
                    };
                    let parent_presented = *self.presented(parent).latest();
                    (
                        parent_target * local_target,
                        parent_presented * local_target,
                        snapped_subtrees.contains(&parent),
                    )
                }
            };
            absolute_targets.insert(id, absolute_target);

            let snap = requests.snaps.get(&id).copied();
            if parent_snaps || snap == Some(Snap::Subtree) {
                snapped_subtrees.insert(id);
            }
            let snaps = parent_snaps || snap.is_some();
            let start = requests.starts.remove(&id).unwrap_or(start);
            let state = &mut self.node_mut(id).state;
            let mut presented = match mem::replace(state, NodeState::Untargeted) {
                NodeState::Shown { presented, .. } => presented,
                NodeState::Targeted(_) => Animated::new(start),
                NodeState::Untargeted => unreachable!("location {id:?} has a target"),
            };
            if snaps {
                presented.snap(absolute_target);
            } else {
                presented.animate_if_changed_with(
                    context,
                    absolute_target,
                    structural_animation::DURATION,
                    structural_animation::INTERPOLATION,
                );
            }
            *state = NodeState::Shown {
                local_target,
                presented,
            };
        }

        assert!(
            requests.starts.is_empty(),
            "locations shown at a start got no absolute target: {:?}",
            requests.starts.keys()
        );
        for (id, node) in &self.nodes {
            assert!(
                !matches!(node.state, NodeState::Shown { .. }) || absolute_targets.contains_key(id),
                "shown location {id:?} has no absolute target after a flush"
            );
        }
    }

    /// Removes `id` and its descendants, and returns the ids it removed.
    fn remove_subtree(&mut self, id: K) -> Vec<K> {
        if self.nodes.remove(&id).is_none() {
            return Vec::new();
        }
        let mut removed = vec![id];
        let mut index = 0;
        while index < removed.len() {
            let parent = removed[index];
            let children: Vec<K> = self
                .nodes
                .iter()
                .filter(|(_, node)| node.parent == Some(parent))
                .map(|(&child, _)| child)
                .collect();
            for child in &children {
                self.nodes.remove(child);
            }
            removed.extend(children);
            index += 1;
        }
        removed
    }

    /// Every node id, each after its parent.
    fn top_down(&self) -> Vec<K> {
        let mut order = Vec::with_capacity(self.nodes.len());
        let mut visited = HashSet::with_capacity(self.nodes.len());
        for &id in self.nodes.keys() {
            self.visit_top_down(id, &mut visited, &mut order);
        }
        order
    }

    fn visit_top_down(&self, id: K, visited: &mut HashSet<K>, order: &mut Vec<K>) {
        if !visited.insert(id) {
            return;
        }
        if let Some(parent) = self.nodes[&id].parent {
            self.visit_top_down(parent, visited, order);
        }
        order.push(id);
    }

    /// The presented transform of `id`, which has to be shown because a shown node hangs under it.
    fn presented(&self, id: K) -> &Animated<Transform> {
        match &self.node(id).state {
            NodeState::Shown { presented, .. } => presented,
            NodeState::Untargeted | NodeState::Targeted(_) => {
                panic!("parent location {id:?} of a shown location is not shown")
            }
        }
    }

    fn node(&self, id: K) -> &Node<K> {
        self.nodes
            .get(&id)
            .unwrap_or_else(|| panic!("location {id:?} is not managed"))
    }

    fn node_mut(&mut self, id: K) -> &mut Node<K> {
        self.nodes
            .get_mut(&id)
            .unwrap_or_else(|| panic!("location {id:?} is not managed"))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};

    use massive_geometry::Quaternion;

    use super::*;

    const PARENT: u32 = 1;
    const CHILD: u32 = 2;
    const OTHER_PARENT: u32 = 3;

    /// A child whose local target stays the same follows a parent that moves, scales, and turns
    /// in 3D rigidly. Its absolute animation therefore never swells against its parent's.
    #[test]
    fn a_child_follows_its_animating_parent_rigidly() {
        let local = Transform::new((40.0, 30.0, 0.0), Quaternion::IDENTITY, 0.5);
        let mut structure = settled_pair(Transform::IDENTITY, local);
        let moved = Transform::new((500.0, -200.0, 80.0), Quaternion::from_rotation_y(1.2), 2.0);

        structure.flush([set_target(PARENT, moved)], &mut at(start()));

        let writes = apply_at(&mut structure, DURATION / 3);
        assert_close(writes[&CHILD], local);
        let writes = apply_at(&mut structure, DURATION);
        assert_eq!(writes[&CHILD], local);
    }

    /// A parent and its child that change in one transaction each start one animation, directly
    /// toward their final targets.
    #[test]
    fn a_flush_starts_one_animation_per_changed_location() {
        let mut structure = settled_pair(Transform::IDENTITY, Transform::IDENTITY);
        let parent_target = Transform::from_scale(0.5);
        let child_target = Transform::from_xy(100.0, 0.0);

        structure.flush(
            [
                set_target(PARENT, parent_target),
                set_target(CHILD, child_target),
            ],
            &mut at(start()),
        );

        let child = structure.presented(CHILD);
        assert_eq!(child.animation_count(), 1);
        assert_eq!(*child.target(), parent_target * child_target);
    }

    /// A re-parented location stays where it is shown, also under a scaled and moved parent, and
    /// its next target animates from there.
    #[test]
    fn a_reparented_location_keeps_its_absolute_transform() {
        let local = Transform::from_xy(10.0, 20.0);
        let mut structure = settled_pair(Transform::from_xy(100.0, 0.0), local);
        let other_parent = Transform::new((300.0, 50.0, 0.0), Quaternion::IDENTITY, 0.5);
        structure.flush(
            [
                insert(OTHER_PARENT, None),
                set_target(OTHER_PARENT, other_parent),
            ],
            &mut at(start()),
        );
        let shown = *structure.presented(CHILD).latest();

        structure.flush(
            [Op::SetParent {
                id: CHILD,
                parent: OTHER_PARENT,
            }],
            &mut at(start()),
        );

        let writes = apply_at(&mut structure, Duration::ZERO);
        assert_close(other_parent * writes[&CHILD], shown);
        assert_eq!(
            *structure.presented(CHILD).target(),
            other_parent * local,
            "the unchanged local target now applies under the new parent"
        );
    }

    /// A location that gets its first target under a parent that still animates starts in the
    /// parent's presented frame, so it rides along instead of jumping to the parent's target.
    #[test]
    fn a_first_target_starts_in_the_animating_parents_frame() {
        let mut structure = Structure::default();
        structure.flush(
            [
                insert(PARENT, None),
                set_target(PARENT, Transform::IDENTITY),
            ],
            &mut at(start()),
        );
        structure.flush(
            [set_target(PARENT, Transform::from_xy(200.0, 0.0))],
            &mut at(start()),
        );
        apply_at(&mut structure, DURATION / 2);
        let local = Transform::from_xy(5.0, 5.0);

        structure.flush(
            [insert(CHILD, Some(PARENT)), set_target(CHILD, local)],
            &mut at(start() + DURATION / 2),
        );

        let parent_shown = *structure.presented(PARENT).latest();
        assert_eq!(*structure.presented(CHILD).latest(), parent_shown * local);
        assert!(structure.presented(CHILD).is_animating());
    }

    /// A location that gets its first target under a settled parent appears at its target.
    #[test]
    fn a_first_target_under_a_settled_parent_does_not_animate() {
        let local = Transform::from_xy(5.0, 5.0);

        let structure = settled_pair(Transform::from_xy(200.0, 0.0), local);

        assert!(!structure.presented(CHILD).is_animating());
    }

    /// A non-animated target, such as on a window resize, snaps the location and everything below
    /// it, also when the children animate toward new targets of their own.
    #[test]
    fn a_non_animated_target_snaps_the_subtree() {
        let mut structure = settled_pair(Transform::IDENTITY, Transform::IDENTITY);
        let parent_target = Transform::from_scale(2.0);
        let child_target = Transform::from_xy(50.0, 0.0);

        structure.flush(
            [
                Op::SetTarget {
                    id: PARENT,
                    target: parent_target,
                    animate: false,
                },
                set_target(CHILD, child_target),
            ],
            &mut at(start()),
        );

        let child = structure.presented(CHILD);
        assert!(!child.is_animating());
        assert_eq!(*child.latest(), parent_target * child_target);
    }

    /// A first target that does not animate snaps only its own location. Content re-parented into
    /// a new group's matrix in the same transaction keeps animating from where it is shown.
    #[test]
    fn a_non_animated_first_target_does_not_snap_reparented_children() {
        let mut structure = settled_pair(Transform::IDENTITY, Transform::from_xy(10.0, 10.0));
        let shown = *structure.presented(CHILD).latest();

        structure.flush(
            [
                insert(OTHER_PARENT, None),
                Op::SetParent {
                    id: CHILD,
                    parent: OTHER_PARENT,
                },
                Op::SetTarget {
                    id: OTHER_PARENT,
                    target: Transform::from_xy(300.0, 0.0),
                    animate: false,
                },
            ],
            &mut at(start()),
        );

        let child = structure.presented(CHILD);
        assert!(child.is_animating());
        assert_eq!(*child.latest(), shown);
    }

    /// A location kept alive after its parent was removed, such as a fading project whose parent
    /// matrix is cleared, leaves with its parent. Its own removal later finds nothing.
    #[test]
    fn removing_a_location_removes_the_locations_below_it() {
        let mut structure = settled_pair(Transform::IDENTITY, Transform::IDENTITY);

        structure.flush([Op::Remove(PARENT)], &mut at(start()));
        structure.flush([Op::Remove(CHILD)], &mut at(start()));

        assert!(structure.nodes.is_empty());
    }

    const DURATION: Duration = structural_animation::DURATION;

    /// A parent and its child, both shown and settled at their targets.
    fn settled_pair(parent: Transform, child: Transform) -> Structure<u32> {
        let mut structure = Structure::default();
        structure.flush(
            [
                insert(PARENT, None),
                insert(CHILD, Some(PARENT)),
                set_target(PARENT, parent),
                set_target(CHILD, child),
            ],
            &mut at(start()),
        );
        structure
    }

    fn insert(id: u32, parent: Option<u32>) -> Op<u32> {
        Op::Insert { id, parent }
    }

    fn set_target(id: u32, target: Transform) -> Op<u32> {
        Op::SetTarget {
            id,
            target,
            animate: true,
        }
    }

    fn apply_at(structure: &mut Structure<u32>, offset: Duration) -> HashMap<u32, Transform> {
        let mut writes = HashMap::new();
        structure.apply(AnimationProgress::Proceed(start() + offset), |id, local| {
            writes.insert(id, local);
        });
        writes
    }

    fn assert_close(actual: Transform, expected: Transform) {
        assert!(
            actual.to_matrix4().abs_diff_eq(expected.to_matrix4(), 1e-9),
            "{actual:?} is not close to {expected:?}"
        );
    }

    /// One start instant shared by all tests, so that offsets from it compare.
    fn start() -> Instant {
        static START: OnceLock<Instant> = OnceLock::new();
        *START.get_or_init(Instant::now)
    }

    fn at(instant: Instant) -> impl AnimationAllocator {
        Allocator(instant)
    }

    struct Allocator(Instant);

    impl AnimationAllocator for Allocator {
        fn allocate_animation_time(&mut self, _duration: Duration) -> Instant {
            self.0
        }
    }
}
