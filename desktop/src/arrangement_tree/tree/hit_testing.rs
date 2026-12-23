//! Hit testing: finding the layout item under a point of the window (ADR 0052).

use std::any::Any;

use massive_geometry::{Point, RayHit};
use massive_renderer::{CameraRay, RenderGeometry};
use massive_scene::LocationSpace;

use super::layout_item_records::LayoutItemRecords;
use super::{ArrangementTree, Hit, LayoutItemKey, LayoutItemRef, Link, TargetBox};

/// Hits whose `t` differs by less count as coplanar, because rounding separates hits in one plane.
///
/// It is about 0.005 px of depth in a window 1000 px high.
const COPLANAR_T_EPSILON: f64 = 1e-7;

impl ArrangementTree {
    /// See [`LayoutItem::set_hit_target`](super::LayoutItem::set_hit_target).
    pub fn set_hit_target(&mut self, item: LayoutItemRef, target: impl Any + Send + Sync) {
        let key = self.live_key(item);
        self.hit_targets.insert(key, Box::new(target));
    }

    /// See [`LayoutItem::set_hit_layer`](super::LayoutItem::set_hit_layer).
    pub fn set_hit_layer(&mut self, item: LayoutItemRef, layer: i16) {
        let key = self.live_key(item);
        self.records[key].hit_layer = layer;
    }

    /// See [`LayoutItem::set_clips_contained_hits`](super::LayoutItem::set_clips_contained_hits).
    pub fn set_clips_contained_hits(&mut self, item: LayoutItemRef, clips: bool) {
        let key = self.live_key(item);
        self.records[key].clips_contained_hits = clips;
    }

    /// See [`current_layout::hit_test`](crate::arrangement_tree::current_layout::hit_test).
    pub fn hit_test<T: Any + Clone>(
        &mut self,
        geometry: &RenderGeometry,
        screen_point: Point,
    ) -> Option<Hit<T>> {
        let Self {
            records,
            hit_targets,
            scratch,
            ..
        } = self;
        let camera_ray = geometry.camera_ray(screen_point)?;
        scratch.hits.clear();
        scratch.hits.extend(
            hit_targets
                .keys()
                .filter_map(|key| records.hit_item(&camera_ray, key)),
        );

        let Hit {
            item,
            target: (),
            local_pos,
            t,
            space,
        } = records.frontmost_hit(&scratch.hits)?;
        let target: &T = hit_targets[item.key()]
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
}

impl LayoutItemRecords {
    /// Returns where `camera_ray` hits the item `key`, if it does.
    fn hit_item(&self, camera_ray: &CameraRay, key: LayoutItemKey) -> Option<Hit<()>> {
        let item = LayoutItemRef::new(key);
        let target = self.target_box(key).filter(|target| target.visible)?;
        let RayHit { t, local_pos } = intersect(camera_ray, &target)?;
        // Checked last, because it walks up the tree and few items get here.
        if self.is_hit_clipped_by_container(camera_ray, key) {
            return None;
        }
        Some(Hit {
            item,
            target: (),
            local_pos,
            t,
            space: target.space,
        })
    }

    /// Returns whether `camera_ray` misses the box of a clipping container of the item `key`.
    ///
    /// An anchor is not a container.
    fn is_hit_clipped_by_container(&self, camera_ray: &CameraRay, key: LayoutItemKey) -> bool {
        let mut current = key;
        while let Link::Contained { parent, .. } = self[current].link {
            if self[parent].clips_contained_hits {
                let clip = self
                    .target_box(parent)
                    .expect("An item with a target box has one for every item above it");
                if intersect(camera_ray, &clip).is_none() {
                    return true;
                }
            }
            current = parent;
        }
        false
    }

    /// Returns the frontmost hit.
    ///
    /// Of several in one plane, the one on the highest hit layer wins, and then the one with the
    /// most parents and anchors above it.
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
                (self[key].hit_layer, self.link_count_of(key), key)
            })
            .copied()
    }
}

/// Computes where `camera_ray` meets `target`.
fn intersect(camera_ray: &CameraRay, target: &TargetBox) -> Option<RayHit> {
    let model = target.bounds.pivoted_at_origin();
    camera_ray.intersect_model_box(model, target.bounds.bounds(), target.space)
}
