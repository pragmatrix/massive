//! Hit testing: finding the layout item under a ray from the camera (ADR 0052).

use std::any::Any;
use std::mem;

use massive_geometry::RayHit;
use massive_scene::{CameraRay, LocationSpace};

use super::layout_item_records::LayoutItemRecords;
use super::{ArrangementTree, Hit, LayoutItem, LayoutItemKey, LayoutItemRef, TargetBox, with_tree};

/// Hits whose `t` differs by less count as coplanar, because rounding separates hits in one plane.
///
/// It is about 0.005 px of depth in a window 1000 px high.
const COPLANAR_T_EPSILON: f64 = 1e-7;

impl LayoutItem {
    /// Makes the item hittable.
    ///
    /// A hit test returns `target`, which says what the item stands for.
    pub fn set_hit_target(&mut self, target: impl Any + Send + Sync) {
        with_tree(|tree| {
            let key = tree.live_key(self.item);
            tree.hit_targets.insert(key, Box::new(target));
        });
    }

    /// Makes a hit test pass through the item again.
    pub fn clear_hit_target(&mut self) {
        with_tree(|tree| {
            let key = tree.live_key(self.item);
            tree.hit_targets.remove(key);
        });
    }
}

impl ArrangementTree {
    /// See [`current_layout::hit_test`](crate::arrangement_tree::current_layout::hit_test).
    pub fn hit_test<T: Any + Clone>(&mut self, camera_ray: &CameraRay) -> Option<Hit<T>> {
        let hits = self.collect_hits(camera_ray, |_, _| true);
        self.frontmost_target(hits)
    }

    /// Returns all hits on `item` and what is inside it, for [`Self::frontmost_target`].
    pub fn hits_inside(&mut self, camera_ray: &CameraRay, item: LayoutItemRef) -> Vec<Hit<()>> {
        self.collect_hits(camera_ray, |records, hit| records.leads_to(hit, item.key()))
    }

    /// Returns the frontmost of `hits` with its target.
    ///
    /// Keeps the memory of `hits` for the next hit test, which would otherwise allocate.
    pub fn frontmost_target<T: Any + Clone>(&mut self, hits: Vec<Hit<()>>) -> Option<Hit<T>> {
        let frontmost = self.records.frontmost_hit(&hits);
        self.scratch.hits = hits;
        let Hit {
            item,
            target: (),
            local_pos,
            t,
            space,
        } = frontmost?;
        let target: &T = self.hit_targets[item.key()]
            .downcast_ref()
            .expect("A hit target is read as the type it was set with");
        Some(Hit {
            item,
            target: target.clone(),
            local_pos,
            t,
            space,
        })
    }

    /// Returns the hits under `camera_ray` on the items that `is_candidate` accepts.
    ///
    /// `is_candidate` is asked only about items that the ray hits.
    fn collect_hits(
        &mut self,
        camera_ray: &CameraRay,
        is_candidate: impl Fn(&LayoutItemRecords, LayoutItemKey) -> bool,
    ) -> Vec<Hit<()>> {
        let mut hits = mem::take(&mut self.scratch.hits);
        hits.clear();
        let records = &self.records;
        hits.extend(
            self.hit_targets
                .keys()
                .filter_map(|key| records.hit_item(camera_ray, key))
                .filter(|hit| is_candidate(records, hit.item.key())),
        );
        hits
    }
}

impl LayoutItemRecords {
    /// Returns where `camera_ray` hits the item `key`, if it does.
    fn hit_item(&self, camera_ray: &CameraRay, key: LayoutItemKey) -> Option<Hit<()>> {
        let item = LayoutItemRef::new(key);
        let target = self.target_box(key).filter(|target| target.visible)?;
        let RayHit { t, local_pos } = intersect(camera_ray, &target)?;
        Some(Hit {
            item,
            target: (),
            local_pos,
            t,
            space: target.space,
        })
    }

    /// Returns the frontmost hit.
    ///
    /// Of several in one plane, the one with the most parents and anchors above it wins.
    fn frontmost_hit(&self, hits: &[Hit<()>]) -> Option<Hit<()>> {
        let in_world_space = |hit: &Hit<()>| match hit.space {
            LocationSpace::Camera => false,
            LocationSpace::World => true,
        };
        // Camera space is in front, even of world-space items that are closer to the camera.
        let nearest = hits.iter().min_by(|a, b| {
            let by_space = in_world_space(a).cmp(&in_world_space(b));
            by_space.then(a.t.total_cmp(&b.t))
        })?;
        // Every hit is compared with the nearest one. If hits were compared in pairs, the winner
        // would depend on their order.
        hits.iter()
            .filter(|hit| hit.space == nearest.space && hit.t - nearest.t <= COPLANAR_T_EPSILON)
            .max_by_key(|hit| {
                let key = hit.item.key();
                // The key keeps the result stable when everything else is equal.
                (self.link_count_of(key), key)
            })
            .copied()
    }
}

/// Computes where `camera_ray` meets `target`.
fn intersect(camera_ray: &CameraRay, target: &TargetBox) -> Option<RayHit> {
    let model = target.bounds.pivoted_at_origin();
    camera_ray.intersect_model_box(model, target.bounds.bounds(), target.space)
}
