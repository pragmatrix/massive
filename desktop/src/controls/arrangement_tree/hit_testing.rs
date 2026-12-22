//! Hit testing: finding the layout item under a point of the window, and its hit target
//! (ADR 0052).

use std::any::Any;

use massive_geometry::{Point, RayHit};
use massive_renderer::RenderGeometry;
use massive_scene::LocationSpace;

use super::layout_item_records::LayoutItemRecords;
use super::{ArrangementTree, Hit, LayoutItemKey, LayoutItemRef, Link, TargetBox};

/// How far the `t` of a hit may lie from the nearest one's to count as coplanar with it. Items in
/// one plane compute `t` through different matrices, so it differs by rounding. `t` is a fraction
/// between the near and the far plane, so the tolerance depends on no scene.
const COPLANAR_T_EPSILON: f64 = 1e-9;

impl ArrangementTree {
    /// Sets `item`'s hit target, the value a hit on it returns. Only an item with one can be hit.
    pub fn set_hit_target(&mut self, item: LayoutItemRef, target: impl Any + Send + Sync) {
        let key = self.live_key(item);
        self.hit_targets.insert(key, Box::new(target));
    }

    /// Sets `item`'s hit layer. Of several coplanar items, the one on the highest layer is hit.
    pub fn set_hit_layer(&mut self, item: LayoutItemRef, layer: i16) {
        let key = self.live_key(item);
        self.records[key].hit_layer = layer;
    }

    /// Sets whether hits on the items `item` contains count only inside its box.
    pub fn set_clips_contained_hits(&mut self, item: LayoutItemRef, clips: bool) {
        let key = self.live_key(item);
        self.records[key].clips_contained_hits = clips;
    }

    /// Finds the visible item with a hit target that the ray under `screen_point` meets first.
    /// Camera space lies in front of world space. Panics when the item's target is not a `T`.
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
        scratch.hits.clear();
        scratch.hits.extend(
            hit_targets
                .keys()
                .filter_map(|key| records.hit_item(geometry, screen_point, key)),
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
    /// Returns where the ray under `screen_point` meets the item `key` names, or `None` when it
    /// misses the item or the item is invisible or clipped there.
    fn hit_item(
        &self,
        geometry: &RenderGeometry,
        screen_point: Point,
        key: LayoutItemKey,
    ) -> Option<Hit<()>> {
        let item = LayoutItemRef::new(key);
        let target = self.target_box(key).filter(|target| target.visible)?;
        let RayHit { t, local_pos } = intersect(geometry, screen_point, &target)?;
        // Checked last, because few items are hit and the check walks up from each.
        if self.is_clipped(geometry, screen_point, key) {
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

    /// Returns whether an item that contains the item `key` names clips, and the ray under
    /// `screen_point` misses its box. An anchor does not contain what is anchored to it.
    fn is_clipped(
        &self,
        geometry: &RenderGeometry,
        screen_point: Point,
        key: LayoutItemKey,
    ) -> bool {
        let mut current = key;
        while let Link::Contained { parent, .. } = self[current].link {
            if self[parent].clips_contained_hits {
                let clip = self
                    .target_box(parent)
                    .expect("An item with a target box has one for every item above it");
                if intersect(geometry, screen_point, &clip).is_none() {
                    return true;
                }
            }
            current = parent;
        }
        false
    }

    /// Returns the hit in front of all others.
    ///
    /// A camera-space hit is in front of every world-space hit. Their `t` cannot be compared,
    /// because each space has a near and a far plane of its own, and an overlay would lose to a
    /// world-space item close to the camera.
    ///
    /// Coplanar hits are measured from the nearest one, because comparing them in pairs would make
    /// the result depend on their order: the first can tie with the second and the second with the
    /// third, while the first and the third do not tie.
    fn frontmost_hit(&self, hits: &[Hit<()>]) -> Option<Hit<()>> {
        let in_world_space = |hit: &Hit<()>| match hit.space {
            LocationSpace::Camera => false,
            LocationSpace::World => true,
        };
        let nearest = hits.iter().min_by(|a, b| {
            let by_space = in_world_space(a).cmp(&in_world_space(b));
            by_space.then(a.t.total_cmp(&b.t))
        })?;
        hits.iter()
            .filter(|hit| hit.space == nearest.space && hit.t - nearest.t <= COPLANAR_T_EPSILON)
            .max_by_key(|hit| {
                let key = hit.item.key();
                // The key decides nothing but keeps the result from flickering.
                (self[key].hit_layer, self.link_count_of(key), key)
            })
            .copied()
    }
}

/// Computes where the ray under `screen_point` meets `target`.
fn intersect(geometry: &RenderGeometry, screen_point: Point, target: &TargetBox) -> Option<RayHit> {
    let model = target.bounds.pivoted_at_origin().to_matrix4();
    geometry.intersect_model_box(screen_point, &model, target.bounds.bounds(), target.space)
}
