//! Hit testing: finding the layout item under a point of the window, and the control its hit goes
//! to (ADR 0052).

use std::any::Any;

use massive_geometry::Point;
use massive_renderer::RenderGeometry;

use super::{ArrangementTree, Hit, HitTarget, LayoutItemKey, LayoutItemRef};

/// How far the `t` of a hit may lie from the nearest one's to count as coplanar with it. Items in
/// one plane compute `t` through different matrices, so it differs by rounding. `t` is a fraction
/// between the near and the far plane, so the tolerance depends on no scene.
const COPLANAR_T_EPSILON: f64 = 1e-9;

impl ArrangementTree {
    /// Sets what a hit on `item` means, or takes it out of hit testing.
    pub fn set_hit_target(&mut self, item: LayoutItemRef, target: Option<HitTarget>) {
        let _ = (item, target);
        todo!()
    }

    /// Sets the layer that breaks ties between `item` and what is coplanar with it.
    pub fn set_hit_layer(&mut self, item: LayoutItemRef, layer: i16) {
        let _ = (item, layer);
        todo!()
    }

    /// Sets whether hits on the items `item` contains count only inside its box.
    pub fn set_clips_contained_hits(&mut self, item: LayoutItemRef, clips: bool) {
        let _ = (item, clips);
        todo!()
    }

    /// Finds the visible item with a hit target that the ray under `screen_point` meets first.
    /// Camera space lies in front of world space.
    pub fn hit_test(&mut self, geometry: &RenderGeometry, screen_point: Point) -> Option<Hit> {
        let _ = (geometry, screen_point, COPLANAR_T_EPSILON);
        todo!()
    }

    /// Returns whether an item that contains the item `key` names clips, and the ray under
    /// `screen_point` misses its box. An anchor does not contain what is anchored to it.
    fn is_clipped(
        &self,
        geometry: &RenderGeometry,
        screen_point: Point,
        key: LayoutItemKey,
    ) -> bool {
        let _ = (geometry, screen_point, key);
        todo!()
    }

    /// Finds the nearest hit target of type `T` at `item` or along its owner chain. Returns `None`
    /// for a dropped item, and panics when the chain reaches a dropped owner.
    pub fn nearest_target<T: Any + Clone>(&self, item: LayoutItemRef) -> Option<T> {
        let _ = item;
        todo!()
    }
}
