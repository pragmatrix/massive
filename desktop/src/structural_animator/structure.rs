//! The scene-free model of the structural animator (ADR 0048, ADR 0049).
//!
//! It knows each managed location's parent, its local target, and the camera's view transform.
//! Settled locations stay attached to their real parent in world space, while locations whose own
//! local target or parent changed lift temporarily into `LocationSpace::Camera` and land back once
//! settled. The animator's scene structure owns the scene handles and writes the parent, transform
//! and alpha this model produces.

use std::collections::{HashMap, HashSet};
use std::fmt::Debug;
use std::hash::Hash;
use std::mem;
use std::ops::Mul;

use massive_animation::{Animated, AnimationAllocator, AnimationProgress, Interpolatable};
use massive_geometry::Transform;

use crate::policy::constants::structural_animation;

/// How a transaction updates the camera's view transform (ADR 0049).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CameraOp {
    /// Animate the camera toward `target`.
    Animate(Transform),
    /// Snap the camera to `target` without animation, landing any lifted locations.
    Snap(Transform),
    /// Stop any running camera animation at the transform currently shown.
    Freeze,
}

/// An operation a presenter or the camera queued. One commit applies the operations of one
/// transaction in order.
#[derive(Debug)]
pub enum Op<K> {
    Insert {
        id: K,
        /// `None` for the top node in `LocationSpace::World`.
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
    /// the first target animates from there. The location starts at its first target's alpha.
    ShowAt {
        id: K,
        local: Transform,
    },
    SetTarget {
        id: K,
        target: Presence,
        animate: bool,
    },
    Camera(CameraOp),
}

/// Where a shown location is parented in the scene for the current frame (ADR 0049).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScenePlacement<K> {
    /// Parented to its real managed parent, or `LocationSpace::World` when `None`.
    Attached(Option<K>),
    /// Temporarily lifted directly into `LocationSpace::Camera` while moving.
    Lifted,
}

/// A location's transform and visibility alpha, which the animator animates together (ADR 0049).
///
/// The scene composes both along the location tree, a parent's presence times a child's. A lifted
/// location leaves that tree, so it animates and shows the product itself, and the alpha of its
/// ancestors stays in what it shows (`opposite_fades_of_parent_and_child_show_no_ghost`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Presence {
    pub transform: Transform,
    pub alpha: f32,
}

impl Presence {
    /// A visible location is opaque, and a hidden one fully transparent (placement visibility).
    pub fn new(transform: Transform, visible: bool) -> Self {
        let alpha = if visible { 1.0 } else { 0.0 };
        Self { transform, alpha }
    }
}

/// The camera's view carries no alpha, so viewing a presence changes only its transform.
impl From<Transform> for Presence {
    fn from(transform: Transform) -> Self {
        Self {
            transform,
            alpha: 1.0,
        }
    }
}

/// Composes a parent's presence with a child's local presence, as the scene does.
impl Mul for Presence {
    type Output = Self;

    fn mul(self, local: Self) -> Self {
        Self {
            transform: self.transform * local.transform,
            alpha: self.alpha * local.alpha,
        }
    }
}

/// The alpha interpolates linearly, which commutes with multiplying by a constant local alpha like
/// the transform's screw does with a constant local transform. A child whose local presence stays
/// the same therefore follows a lifted parent rigidly in both (ADR 0048).
impl Interpolatable for Presence {
    fn interpolate(from: &Self, to: &Self, t: f64) -> Self {
        Self {
            transform: Interpolatable::interpolate(&from.transform, &to.transform, t),
            alpha: Interpolatable::interpolate(&from.alpha, &to.alpha, t),
        }
    }
}

/// Every managed location in one flat table, keyed by `K`, alongside the camera's view transform.
///
/// The camera transform maps world coordinates into camera space at `pixel_perfect_distance`.
/// Settled locations stay attached to their real parents in world space; moving locations lift
/// temporarily into camera space so camera and layout transitions share one `Sim(3)` path
/// (ADR 0049).
#[derive(Debug)]
pub struct Structure<K> {
    camera: Animated<Transform>,
    nodes: HashMap<K, Node<K>>,
}

impl<K> Default for Structure<K> {
    fn default() -> Self {
        Self::new(Transform::IDENTITY)
    }
}

impl<K> Structure<K> {
    /// Creates an empty structure with the camera starting at `camera_view`.
    pub fn new(camera_view: Transform) -> Self {
        Self {
            camera: camera_view.into(),
            nodes: HashMap::new(),
        }
    }
}

impl<K: Copy + Eq + Hash + Debug> Structure<K> {
    /// Commits the operations of one transaction in order, then retargets the camera and every
    /// affected node once.
    ///
    /// An on-screen [`Snapshot`] is captured before any operation mutates parents or local
    /// targets, so takeoff positions reflect what is on screen regardless of operation order
    /// (ADR 0049, `set_target_on_parent_before_reparent_keeps_childs_takeoff_position`).
    pub fn commit(
        &mut self,
        ops: impl IntoIterator<Item = Op<K>>,
        context: &mut dyn AnimationAllocator,
    ) {
        let v_cur = *self.camera.latest();
        let mut snapshot = Snapshot {
            screens: self.current_screens(v_cur),
            locals: self.current_locals(),
        };
        let requests = self.apply_ops(ops, &mut snapshot);
        self.retarget(v_cur, snapshot, requests, context);
    }

    /// Advances the camera and every lifted node to `progress`, calls `write` with each shown
    /// node's scene placement and presence, and returns the camera's current view transform.
    ///
    /// Nodes are visited top-down so a lifted node lands back under its real parent only once the
    /// camera, the node itself, and every ancestor above it are settled in world space (ADR 0049,
    /// `a_lifted_child_waits_for_a_lifted_grandparent_before_landing`).
    pub fn apply(
        &mut self,
        progress: AnimationProgress,
        mut write: impl FnMut(K, ScenePlacement<K>, Presence),
    ) -> Transform {
        let camera_view = *self.camera.proceed_with(progress);
        let camera_animating = self.camera.is_animating();
        let mut in_world: HashSet<K> = HashSet::with_capacity(self.nodes.len());

        for id in self.top_down() {
            let parent = self.nodes[&id].parent;
            let parent_in_world = parent.is_none_or(|parent| in_world.contains(&parent));

            let NodeState::Shown {
                local_target,
                motion,
            } = &mut self.node_mut(id).state
            else {
                continue;
            };

            let local_target = *local_target;
            match motion {
                Motion::Attached => {
                    if parent_in_world {
                        in_world.insert(id);
                    }
                    write(id, ScenePlacement::Attached(parent), local_target);
                }
                Motion::Lifted(screen) => {
                    let shown = *screen.proceed_with(progress);
                    if !camera_animating && !screen.is_animating() && parent_in_world {
                        *motion = Motion::Attached;
                        in_world.insert(id);
                        write(id, ScenePlacement::Attached(parent), local_target);
                    } else {
                        write(id, ScenePlacement::Lifted, shown);
                    }
                }
            }
        }

        camera_view
    }

    /// Whether the camera's own animation is currently running.
    pub fn camera_is_animating(&self) -> bool {
        self.camera.is_animating()
    }

    /// Each shown node's current presence in camera space before a commit mutates the tree.
    fn current_screens(&self, camera_view: Transform) -> HashMap<K, Presence> {
        let mut screens = HashMap::with_capacity(self.nodes.len());
        for id in self.top_down() {
            let node = &self.nodes[&id];
            let NodeState::Shown {
                local_target,
                motion,
            } = &node.state
            else {
                continue;
            };
            let screen = match motion {
                Motion::Lifted(presented) => *presented.latest(),
                Motion::Attached => {
                    let parent_screen = match node.parent {
                        None => camera_view.into(),
                        Some(parent) => screens[&parent],
                    };
                    parent_screen * *local_target
                }
            };
            screens.insert(id, screen);
        }
        screens
    }

    /// Each shown node's local target before commit, used to tell whether the commit changed it.
    fn current_locals(&self) -> HashMap<K, Presence> {
        self.nodes
            .iter()
            .filter_map(|(&id, node)| match node.state {
                NodeState::Shown { local_target, .. } => Some((id, local_target)),
                NodeState::Untargeted | NodeState::Targeted(_) => None,
            })
            .collect()
    }

    /// Applies `ops` in order and returns what they ask the retargeting pass for.
    fn apply_ops(
        &mut self,
        ops: impl IntoIterator<Item = Op<K>>,
        snapshot: &mut Snapshot<K>,
    ) -> CommitRequests<K> {
        let mut requests = CommitRequests {
            camera: None,
            snaps: HashMap::new(),
            show_ats: HashMap::new(),
            reparented: HashSet::new(),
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
                        requests.show_ats.remove(&removed);
                        requests.reparented.remove(&removed);
                        snapshot.screens.remove(&removed);
                        snapshot.locals.remove(&removed);
                    }
                }
                Op::SetParent { id, parent } => {
                    self.node_mut(id).parent = Some(parent);
                    requests.reparented.insert(id);
                }
                Op::ShowAt { id, local } => {
                    let node = self.node(id);
                    assert!(
                        !matches!(node.state, NodeState::Shown { .. }),
                        "location {id:?} is shown at a start only before it is shown"
                    );
                    requests.show_ats.insert(id, local);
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
                Op::Camera(camera_op) => {
                    requests.camera = Some(camera_op);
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

    /// Updates the camera and retargets every affected node top-down.
    ///
    /// Attached nodes whose own parent and local target did not change stay attached, so pure
    /// camera moves and rigid subtrees run no node animations and emit no scene updates (ADR 0049).
    fn retarget(
        &mut self,
        v_cur: Transform,
        snapshot: Snapshot<K>,
        mut requests: CommitRequests<K>,
        context: &mut dyn AnimationAllocator,
    ) {
        let camera_snapped = match requests.camera {
            Some(CameraOp::Animate(target)) => {
                self.camera.animate_if_changed_with(
                    context,
                    target,
                    structural_animation::DURATION,
                    structural_animation::INTERPOLATION,
                );
                false
            }
            Some(CameraOp::Snap(target)) => {
                self.camera.snap(target);
                true
            }
            Some(CameraOp::Freeze) => {
                self.camera.snap(v_cur);
                false
            }
            None => false,
        };
        let camera_now: Presence = (*self.camera.latest()).into();
        let v_target: Presence = (*self.camera.target()).into();

        let mut world_targets: HashMap<K, Presence> = HashMap::new();
        let mut current_screens: HashMap<K, Presence> = HashMap::new();
        let mut snapped_subtrees: HashSet<K> = HashSet::new();

        for id in self.top_down() {
            let node = &self.nodes[&id];
            let Some(local_target) = node.state.local_target() else {
                continue;
            };
            let (world_target, parent_cur_screen, parent_snaps) = match node.parent {
                None => (local_target, camera_now, camera_snapped),
                Some(parent) => {
                    let Some(&parent_world) = world_targets.get(&parent) else {
                        continue;
                    };
                    (
                        parent_world * local_target,
                        current_screens[&parent],
                        snapped_subtrees.contains(&parent),
                    )
                }
            };
            world_targets.insert(id, world_target);
            let screen_target = v_target * world_target;

            let snap = requests.snaps.get(&id).copied();
            if parent_snaps || snap == Some(Snap::Subtree) {
                snapped_subtrees.insert(id);
            }
            let snaps = parent_snaps || snap.is_some();
            let show_at = requests.show_ats.remove(&id);
            let reparented = requests.reparented.contains(&id);
            let local_changed = snapshot
                .locals
                .get(&id)
                .is_some_and(|&old| old != local_target);

            let state = &mut self.node_mut(id).state;
            let previous = mem::replace(state, NodeState::Untargeted);
            let (motion, cur_screen) = if snaps {
                (Motion::Attached, parent_cur_screen * local_target)
            } else {
                match previous {
                    NodeState::Targeted(_) => match show_at {
                        Some(local_start) => {
                            let local_start = Presence {
                                transform: local_start,
                                alpha: local_target.alpha,
                            };
                            let start_screen = parent_cur_screen * local_start;
                            let mut screen = Animated::new(start_screen);
                            screen.animate_if_changed_with(
                                context,
                                screen_target,
                                structural_animation::DURATION,
                                structural_animation::INTERPOLATION,
                            );
                            (Motion::Lifted(screen), start_screen)
                        }
                        None => (Motion::Attached, parent_cur_screen * local_target),
                    },
                    NodeState::Shown {
                        motion: Motion::Lifted(mut screen),
                        ..
                    } => {
                        let cur_screen = *screen.latest();
                        screen.animate_if_changed_with(
                            context,
                            screen_target,
                            structural_animation::DURATION,
                            structural_animation::INTERPOLATION,
                        );
                        (Motion::Lifted(screen), cur_screen)
                    }
                    NodeState::Shown {
                        motion: Motion::Attached,
                        ..
                    } if reparented || local_changed => {
                        let start_screen = snapshot.screens[&id];
                        let mut screen = Animated::new(start_screen);
                        screen.animate_if_changed_with(
                            context,
                            screen_target,
                            structural_animation::DURATION,
                            structural_animation::INTERPOLATION,
                        );
                        (Motion::Lifted(screen), start_screen)
                    }
                    NodeState::Shown {
                        motion: Motion::Attached,
                        ..
                    } => (Motion::Attached, parent_cur_screen * local_target),
                    NodeState::Untargeted => unreachable!("location {id:?} has a target"),
                }
            };

            current_screens.insert(id, cur_screen);
            *state = NodeState::Shown {
                local_target,
                motion,
            };
        }

        assert!(
            requests.show_ats.is_empty(),
            "locations shown at a start got no absolute target: {:?}",
            requests.show_ats.keys()
        );
        for (id, node) in &self.nodes {
            assert!(
                !matches!(node.state, NodeState::Shown { .. }) || world_targets.contains_key(id),
                "shown location {id:?} has no absolute target after a commit"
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

#[derive(Debug)]
struct Node<K> {
    /// `None` for the top node in `LocationSpace::World`.
    parent: Option<K>,
    state: NodeState,
}

/// How far a node got toward being shown.
#[derive(Debug)]
enum NodeState {
    /// The node waits for its first target.
    Untargeted,
    /// The node has a target relative to its parent, but an ancestor has none yet, so it is not
    /// shown.
    Targeted(Presence),
    /// The node is shown in the scene.
    Shown {
        local_target: Presence,
        motion: Motion,
    },
}

impl NodeState {
    fn local_target(&self) -> Option<Presence> {
        match self {
            Self::Untargeted => None,
            Self::Targeted(local_target) | Self::Shown { local_target, .. } => Some(*local_target),
        }
    }
}

/// Whether a shown location currently sits under its real parent or lifted into camera space
/// (ADR 0049).
#[derive(Debug)]
enum Motion {
    Attached,
    Lifted(Animated<Presence>),
}

/// On-screen presences and local targets captured before a commit mutates the tree.
#[derive(Debug)]
struct Snapshot<K> {
    screens: HashMap<K, Presence>,
    locals: HashMap<K, Presence>,
}

/// What the operations of one commit ask the retargeting pass for, beyond the nodes' targets.
#[derive(Debug)]
struct CommitRequests<K> {
    camera: Option<CameraOp>,
    snaps: HashMap<K, Snap>,
    /// Local start transforms passed to `ShowAt`, resolved against the parent's screen frame.
    show_ats: HashMap<K, Transform>,
    reparented: HashSet<K>,
}

/// How far a non-animated target snaps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Snap {
    /// The node and every descendant snap to `Attached`, such as on a window resize.
    Subtree,
    /// Only the node snaps. A first target snaps only its own node, so that content re-parented
    /// into a new matrix stays lifted and keeps animating from where it is shown.
    Node,
}

#[cfg(test)]
mod tests {
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};

    use massive_animation::interpolate;
    use massive_geometry::Quaternion;

    use super::*;

    const PARENT: u32 = 1;
    const CHILD: u32 = 2;
    const OTHER_PARENT: u32 = 3;
    const GRANDCHILD: u32 = 4;

    /// A pure camera move animates only the camera and leaves every stationary node attached in
    /// world space with its exact local target (ADR 0049).
    #[test]
    fn a_pure_camera_move_keeps_nodes_attached_in_world_space() {
        let local = Transform::new((40.0, 30.0, 0.0), Quaternion::IDENTITY, 0.5);
        let mut structure = settled_pair(Transform::from_xy(100.0, 0.0), local);
        let camera_target = Transform::new((-200.0, 50.0, 0.0), Quaternion::IDENTITY, 0.8);

        structure.commit(
            [Op::Camera(CameraOp::Animate(camera_target))],
            &mut at(start()),
        );

        let (camera, writes) = apply_at(&mut structure, DURATION / 2);
        assert_ne!(camera, Transform::IDENTITY);
        assert_ne!(camera, camera_target);
        assert_eq!(
            writes[&PARENT],
            (
                ScenePlacement::Attached(None),
                Transform::from_xy(100.0, 0.0)
            )
        );
        assert_eq!(
            writes[&CHILD],
            (ScenePlacement::Attached(Some(PARENT)), local)
        );
    }

    /// Freezing the camera mid-move stops attached nodes immediately with zero drift while lifted
    /// nodes retarget smoothly toward the frozen view without snapping (ADR 0049).
    #[test]
    fn freezing_the_camera_stops_attached_nodes_without_snapping_lifted_ones() {
        let mut structure = settled_pair(Transform::IDENTITY, Transform::from_xy(10.0, 0.0));
        structure.commit(
            [
                insert(OTHER_PARENT, None),
                set_target(OTHER_PARENT, Transform::from_xy(500.0, 0.0)),
            ],
            &mut at(start()),
        );
        let camera_target = Transform::new((-300.0, 0.0, 0.0), Quaternion::IDENTITY, 0.5);
        let child_target = Transform::from_xy(200.0, 0.0);

        structure.commit(
            [
                Op::Camera(CameraOp::Animate(camera_target)),
                set_target(CHILD, child_target),
            ],
            &mut at(start()),
        );
        let (frozen_camera, mid_writes) = apply_at(&mut structure, DURATION / 2);
        let child_at_freeze = mid_writes[&CHILD].1;

        structure.commit(
            [Op::Camera(CameraOp::Freeze)],
            &mut at(start() + DURATION / 2),
        );

        let (camera_after, after_writes) = apply_at(&mut structure, DURATION * 3 / 4);
        assert_eq!(camera_after, frozen_camera);
        assert_eq!(
            after_writes[&OTHER_PARENT],
            (
                ScenePlacement::Attached(None),
                Transform::from_xy(500.0, 0.0)
            ),
            "stationary nodes stay attached and stop dead with the frozen camera"
        );
        assert_eq!(after_writes[&CHILD].0, ScenePlacement::Lifted);
        assert_ne!(
            after_writes[&CHILD].1,
            frozen_camera * child_target,
            "lifted nodes keep blending toward the frozen view instead of snapping"
        );
        assert_ne!(after_writes[&CHILD].1, child_at_freeze);

        // Once the lifted child finishes its retargeted blend, it lands back under its parent.
        let (_, landed) = apply_at(&mut structure, DURATION + DURATION / 2);
        assert_eq!(
            landed[&CHILD],
            (ScenePlacement::Attached(Some(PARENT)), child_target)
        );
    }

    /// Grouping moves a framed node `x` and a grouped node `a1` while the camera moves to keep `x`
    /// framed. `x` stays bit-for-bit still on screen, and `a1` follows one camera-space `Sim(3)`
    /// screw before both land back in world space (ADR 0049).
    #[test]
    fn simultaneous_camera_and_layout_motion_keeps_framed_content_still_and_moving_content_on_one_screw()
     {
        let mut structure = Structure::default();
        let x_start = Transform::from_xy(100.0, 0.0);
        let a1_start = Transform::from_xy(400.0, 0.0);
        structure.commit(
            [
                insert(PARENT, None),
                set_target(PARENT, Transform::IDENTITY),
                insert(CHILD, Some(PARENT)),
                set_target(CHILD, x_start),
                insert(OTHER_PARENT, Some(PARENT)),
                set_target(OTHER_PARENT, a1_start),
            ],
            &mut at(start()),
        );

        let x_end = Transform::new((200.0, 40.0, 0.0), Quaternion::IDENTITY, 0.5);
        let a1_end = Transform::new((350.0, 90.0, 0.0), Quaternion::IDENTITY, 0.25);
        // Camera moves so `x` stays at the exact same screen transform (`V_end * x_end == x_start`).
        let camera_end = x_start * x_end.inverse();

        structure.commit(
            [
                Op::Camera(CameraOp::Animate(camera_end)),
                set_target(CHILD, x_end),
                set_target(OTHER_PARENT, a1_end),
            ],
            &mut at(start()),
        );

        let (mid_camera, mid) = apply_at(&mut structure, DURATION / 2);
        assert_ne!(mid_camera, Transform::IDENTITY);
        assert_eq!(mid[&CHILD].0, ScenePlacement::Lifted);
        assert_close(mid[&CHILD].1, x_start);

        let eased_t =
            massive_animation::Ease::interpolate(0.5, structural_animation::INTERPOLATION);
        let expected_a1 = interpolate(&a1_start, &(camera_end * a1_end), eased_t);
        assert_eq!(mid[&OTHER_PARENT].0, ScenePlacement::Lifted);
        assert_close(mid[&OTHER_PARENT].1, expected_a1);

        let (end_camera, end) = apply_at(&mut structure, DURATION);
        assert_eq!(end_camera, camera_end);
        assert_eq!(end[&CHILD], (ScenePlacement::Attached(Some(PARENT)), x_end));
        assert_eq!(
            end[&OTHER_PARENT],
            (ScenePlacement::Attached(Some(PARENT)), a1_end)
        );
    }

    /// A child whose local target stays the same stays attached to a lifting parent, inheriting
    /// `LocationSpace::Camera` and following the parent rigidly without its own animation.
    #[test]
    fn a_child_rides_a_lifting_parent_attached() {
        let local = Transform::new((40.0, 30.0, 0.0), Quaternion::IDENTITY, 0.5);
        let mut structure = settled_pair(Transform::IDENTITY, local);
        let moved = Transform::new((500.0, -200.0, 80.0), Quaternion::from_rotation_y(1.2), 2.0);

        structure.commit([set_target(PARENT, moved)], &mut at(start()));

        let (_, writes) = apply_at(&mut structure, DURATION / 3);
        assert_eq!(writes[&PARENT].0, ScenePlacement::Lifted);
        assert_eq!(
            writes[&CHILD],
            (ScenePlacement::Attached(Some(PARENT)), local)
        );

        let (_, landed) = apply_at(&mut structure, DURATION);
        assert_eq!(landed[&PARENT], (ScenePlacement::Attached(None), moved));
        assert_eq!(
            landed[&CHILD],
            (ScenePlacement::Attached(Some(PARENT)), local)
        );
    }

    /// Updating a parent's local target before re-parenting its child in the same transaction
    /// still launches the child from its pre-commit on-screen position (ADR 0049).
    #[test]
    fn set_target_on_parent_before_reparent_keeps_childs_takeoff_position() {
        let old_parent = Transform::from_xy(100.0, 0.0);
        let old_local = Transform::from_xy(10.0, 20.0);
        let mut structure = settled_pair(old_parent, old_local);
        let other_parent = Transform::new((300.0, 50.0, 0.0), Quaternion::IDENTITY, 0.5);
        structure.commit(
            [
                insert(OTHER_PARENT, None),
                set_target(OTHER_PARENT, other_parent),
            ],
            &mut at(start()),
        );
        let expected_start = old_parent * old_local;

        // `SetTarget(PARENT)` arrives before `SetParent(CHILD)` in the same commit.
        structure.commit(
            [
                set_target(PARENT, Transform::from_xy(999.0, 0.0)),
                Op::SetParent {
                    id: CHILD,
                    parent: OTHER_PARENT,
                },
            ],
            &mut at(start()),
        );

        let (_, writes) = apply_at(&mut structure, Duration::ZERO);
        assert_eq!(writes[&CHILD].0, ScenePlacement::Lifted);
        assert_close(writes[&CHILD].1, expected_start);
    }

    /// A lifted grandchild whose own animation finishes early must stay lifted until a lifted
    /// grandparent above its attached parent lands, preventing a jump into the moving parent frame
    /// (ADR 0049).
    #[test]
    fn a_lifted_child_waits_for_a_lifted_grandparent_before_landing() {
        let mut structure = settled_pair(Transform::IDENTITY, Transform::from_xy(10.0, 0.0));
        structure.commit(
            [
                insert(GRANDCHILD, Some(CHILD)),
                set_target(GRANDCHILD, Transform::from_xy(5.0, 0.0)),
            ],
            &mut at(start()),
        );

        // Move grandparent (`PARENT`) and `GRANDCHILD` while middle `CHILD` stays attached.
        let gp_target = Transform::from_xy(100.0, 0.0);
        let gc_target = Transform::from_xy(50.0, 0.0);
        structure.commit(
            [
                set_target(PARENT, gp_target),
                set_target(GRANDCHILD, gc_target),
            ],
            &mut at(start()),
        );
        apply_at(&mut structure, DURATION / 2);

        // Interrupt `PARENT` and adjust `GRANDCHILD` so `GRANDCHILD`'s screen target stays equal
        // to its current target (no new animation on `GRANDCHILD`, while `PARENT` runs to 1.5x).
        let gp_target_2 = Transform::from_xy(200.0, 0.0);
        let gc_target_2 = Transform::from_xy(-50.0, 0.0);
        assert_eq!(
            gp_target * Transform::from_xy(10.0, 0.0) * gc_target,
            gp_target_2 * Transform::from_xy(10.0, 0.0) * gc_target_2
        );
        structure.commit(
            [
                set_target(PARENT, gp_target_2),
                set_target(GRANDCHILD, gc_target_2),
            ],
            &mut at(start() + DURATION / 2),
        );

        // At `DURATION`, `GRANDCHILD` has reached its target, while `PARENT` is still flying.
        let (_, mid) = apply_at(&mut structure, DURATION);
        assert_eq!(mid[&PARENT].0, ScenePlacement::Lifted);
        assert_eq!(mid[&CHILD].0, ScenePlacement::Attached(Some(PARENT)));
        assert_eq!(
            mid[&GRANDCHILD].0,
            ScenePlacement::Lifted,
            "grandchild must not land under an attached parent whose grandparent is still lifted"
        );

        // Once `PARENT` finishes at `1.5 * DURATION`, both `PARENT` and `GRANDCHILD` land together.
        let (_, end) = apply_at(&mut structure, DURATION + DURATION / 2);
        assert_eq!(end[&PARENT], (ScenePlacement::Attached(None), gp_target_2));
        assert_eq!(
            end[&GRANDCHILD],
            (ScenePlacement::Attached(Some(CHILD)), gc_target_2)
        );
    }

    /// A non-animated target, such as on a window resize, snaps the location and every descendant
    /// straight to `Attached`, even when a child asks to animate.
    #[test]
    fn a_non_animated_target_snaps_the_subtree() {
        let mut structure = settled_pair(Transform::IDENTITY, Transform::IDENTITY);
        let parent_target = Transform::from_scale(2.0);
        let child_target = Transform::from_xy(50.0, 0.0);

        structure.commit(
            [
                Op::SetTarget {
                    id: PARENT,
                    target: parent_target.into(),
                    animate: false,
                },
                set_target(CHILD, child_target),
            ],
            &mut at(start()),
        );

        let (_, writes) = apply_at(&mut structure, Duration::ZERO);
        assert_eq!(
            writes[&PARENT],
            (ScenePlacement::Attached(None), parent_target)
        );
        assert_eq!(
            writes[&CHILD],
            (ScenePlacement::Attached(Some(PARENT)), child_target)
        );
    }

    /// A first target that does not animate snaps only its own location. Content re-parented into
    /// a new group's matrix in the same transaction stays lifted and animates from where it is
    /// shown.
    #[test]
    fn a_non_animated_first_target_does_not_snap_reparented_children() {
        let mut structure = settled_pair(Transform::IDENTITY, Transform::from_xy(10.0, 10.0));

        structure.commit(
            [
                insert(OTHER_PARENT, None),
                Op::SetParent {
                    id: CHILD,
                    parent: OTHER_PARENT,
                },
                Op::SetTarget {
                    id: OTHER_PARENT,
                    target: Transform::from_xy(300.0, 0.0).into(),
                    animate: false,
                },
            ],
            &mut at(start()),
        );

        let (_, writes) = apply_at(&mut structure, Duration::ZERO);
        assert_eq!(
            writes[&OTHER_PARENT],
            (
                ScenePlacement::Attached(None),
                Transform::from_xy(300.0, 0.0)
            )
        );
        assert_eq!(writes[&CHILD].0, ScenePlacement::Lifted);
        assert_close(writes[&CHILD].1, Transform::from_xy(10.0, 10.0));
    }

    /// A parent that fades in while its child fades out starts and ends with the child invisible.
    /// The child lifts and animates the product itself, so it stays invisible throughout instead of
    /// showing the product of two fades, which peaks at a quarter halfway.
    #[test]
    fn opposite_fades_of_parent_and_child_show_no_ghost() {
        let child_local = Transform::from_xy(10.0, 0.0);
        let mut structure = Structure::default();
        structure.commit(
            [
                insert(PARENT, None),
                insert(CHILD, Some(PARENT)),
                set_visibility(PARENT, Transform::IDENTITY, false),
                set_target(CHILD, child_local),
            ],
            &mut at(start()),
        );

        structure.commit(
            [
                set_visibility(PARENT, Transform::IDENTITY, true),
                set_visibility(CHILD, child_local, false),
            ],
            &mut at(start()),
        );

        let mid = alphas_at(&mut structure, DURATION / 2);
        assert_eq!(mid[&PARENT].0, ScenePlacement::Lifted);
        assert!(0.0 < mid[&PARENT].1 && mid[&PARENT].1 < 1.0);
        assert_eq!(mid[&CHILD], (ScenePlacement::Lifted, 0.0));

        let end = alphas_at(&mut structure, DURATION);
        assert_eq!(end[&PARENT], (ScenePlacement::Attached(None), 1.0));
        assert_eq!(end[&CHILD], (ScenePlacement::Attached(Some(PARENT)), 0.0));
    }

    /// A child moved under a hidden parent starts at the alpha it is shown with and fades out from
    /// there, instead of taking its new ancestors' alpha at once.
    #[test]
    fn a_reparented_child_fades_from_its_shown_alpha() {
        let mut structure = settled_pair(Transform::IDENTITY, Transform::from_xy(10.0, 0.0));
        structure.commit(
            [
                insert(OTHER_PARENT, None),
                set_visibility(OTHER_PARENT, Transform::from_xy(300.0, 0.0), false),
            ],
            &mut at(start()),
        );

        structure.commit(
            [Op::SetParent {
                id: CHILD,
                parent: OTHER_PARENT,
            }],
            &mut at(start()),
        );

        assert_eq!(
            alphas_at(&mut structure, Duration::ZERO)[&CHILD],
            (ScenePlacement::Lifted, 1.0)
        );
        let mid = alphas_at(&mut structure, DURATION / 2)[&CHILD].1;
        assert!(0.0 < mid && mid < 1.0);
        assert_eq!(
            alphas_at(&mut structure, DURATION)[&CHILD],
            (ScenePlacement::Attached(Some(OTHER_PARENT)), 1.0),
            "a landed child writes its local alpha, and its hidden parent hides it"
        );
    }

    /// A location shown at a start appears at its first target's alpha, so an instance opened into
    /// a collapsed visor does not fade out from opaque.
    #[test]
    fn a_location_shown_at_a_start_appears_at_its_first_targets_alpha() {
        let mut structure = settled_pair(Transform::IDENTITY, Transform::from_xy(10.0, 0.0));

        structure.commit(
            [
                insert(GRANDCHILD, Some(CHILD)),
                Op::ShowAt {
                    id: GRANDCHILD,
                    local: Transform::from_xy(-100.0, 0.0),
                },
                set_visibility(GRANDCHILD, Transform::from_xy(5.0, 0.0), false),
            ],
            &mut at(start()),
        );

        assert_eq!(
            alphas_at(&mut structure, Duration::ZERO)[&GRANDCHILD],
            (ScenePlacement::Lifted, 0.0)
        );
    }

    /// A location kept alive after its parent was removed, such as a fading project whose parent
    /// matrix is cleared, leaves with its parent. Its own removal later finds nothing.
    #[test]
    fn removing_a_location_removes_the_locations_below_it() {
        let mut structure = settled_pair(Transform::IDENTITY, Transform::IDENTITY);

        structure.commit([Op::Remove(PARENT)], &mut at(start()));
        structure.commit([Op::Remove(CHILD)], &mut at(start()));

        assert!(structure.nodes.is_empty());
    }

    const DURATION: Duration = structural_animation::DURATION;

    /// A parent and its child, both shown and settled at their targets.
    fn settled_pair(parent: Transform, child: Transform) -> Structure<u32> {
        let mut structure = Structure::default();
        structure.commit(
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
        set_visibility(id, target, true)
    }

    fn set_visibility(id: u32, target: Transform, visible: bool) -> Op<u32> {
        Op::SetTarget {
            id,
            target: Presence::new(target, visible),
            animate: true,
        }
    }

    /// Applies the structure at `offset` and returns the camera and each node's written transform.
    fn apply_at(
        structure: &mut Structure<u32>,
        offset: Duration,
    ) -> (Transform, HashMap<u32, (ScenePlacement<u32>, Transform)>) {
        let (camera, writes) = apply_presences_at(structure, offset);
        let transforms = writes
            .into_iter()
            .map(|(id, (placement, presence))| (id, (placement, presence.transform)))
            .collect();
        (camera, transforms)
    }

    /// Applies the structure at `offset` and returns each node's written alpha.
    fn alphas_at(
        structure: &mut Structure<u32>,
        offset: Duration,
    ) -> HashMap<u32, (ScenePlacement<u32>, f32)> {
        let (_, writes) = apply_presences_at(structure, offset);
        writes
            .into_iter()
            .map(|(id, (placement, presence))| (id, (placement, presence.alpha)))
            .collect()
    }

    fn apply_presences_at(
        structure: &mut Structure<u32>,
        offset: Duration,
    ) -> (Transform, HashMap<u32, (ScenePlacement<u32>, Presence)>) {
        let mut writes = HashMap::new();
        let camera = structure.apply(
            AnimationProgress::Proceed(start() + offset),
            |id, placement, presence| {
                writes.insert(id, (placement, presence));
            },
        );
        (camera, writes)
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
