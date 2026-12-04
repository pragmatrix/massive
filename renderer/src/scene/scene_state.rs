use massive_scene::{ChangedIds, Id, Location, RenderSceneChange, Visual};

use crate::scene::structural_animations::StructuralAnimations;
use crate::scene::{AnimationFrame, LocationTransforms, Scene};
use crate::{TransactionManager, Version};

/// The renderer's CPU-side copy of the scene: its contents, versions, pending changes, and the
/// location matrices derived from it.
///
/// It holds no GPU device, so updating it never touches the GPU and is safe without rendering,
/// for example while the window is occluded.
#[derive(Debug, Default)]
pub struct SceneState {
    transaction_manager: TransactionManager,
    scene: Scene,
    /// The changed visuals since the previous draw call.
    changed_visuals: ChangedIds<Visual>,
    locations: LocationTransforms,
    animations: StructuralAnimations,
    /// The version the locations were last resolved at. Every applied change opens a new
    /// version, so while it is current, no location, transform, or visual changed and resolving
    /// again would recompute nothing.
    resolved_at: Version,
}

impl SceneState {
    /// Apply one scene change batch and advance the structural animations to `frame` (ADR 0050).
    ///
    /// Call it for every rendered frame, even without changes, so that animations keep moving. No
    /// expensive value computation is done here. Nothing opens a new version unless the batch
    /// changes something or an animation moved.
    pub fn apply_changes(&mut self, changes: Vec<RenderSceneChange>, frame: AnimationFrame) {
        let written = !changes.is_empty();
        // The version of the changes without a location transition. Opened by the first of them,
        // and again by the first after each location transition, so a structural animation can
        // tell whether its location was written after its transition.
        let mut transaction = None;
        for change in changes {
            match change {
                RenderSceneChange::LocationTransition(transition) => {
                    transaction = None;
                    let version = self.transaction_manager.new_transaction().current_version();
                    self.animations.transition(
                        &mut self.scene,
                        transition,
                        version,
                        frame.camera_view,
                    );
                }
                change => {
                    if let RenderSceneChange::Visual(visual_change) = &change {
                        self.changed_visuals.add(visual_change.id());
                    }
                    let transaction = transaction
                        .get_or_insert_with(|| self.transaction_manager.new_transaction());
                    self.scene.apply(change, transaction);
                }
            }
        }
        let mut version = written.then(|| self.transaction_manager.current());

        for (id, presence) in self.animations.advance(&self.scene, written, frame) {
            self.scene.update_animated_presence(id, presence, || {
                *version.get_or_insert_with(|| {
                    self.transaction_manager.new_transaction().current_version()
                })
            });
        }
    }

    /// Drain the visuals that changed since the previous call, each with its current state, or
    /// `None` when it was deleted.
    pub fn take_changed_visuals(&mut self) -> impl Iterator<Item = (Id<Visual>, Option<&Visual>)> {
        let visuals = self.scene.visuals();
        self.changed_visuals
            .take_all()
            .map(move |id| (id, visuals[id].as_ref()))
    }

    /// Bring the matrices of the given locations up to date with the latest applied changes.
    ///
    /// Does not consume `location_ids` when nothing changed since the previous call.
    pub fn resolve_locations(&mut self, location_ids: impl Iterator<Item = Id<Location>>) {
        let head_version = self.transaction_manager.current();
        if self.resolved_at == head_version {
            return;
        }
        let transaction = self.transaction_manager.current_transaction();
        self.locations
            .resolve_locations_and_matrices(&self.scene, &transaction, location_ids);
        self.resolved_at = head_version;
    }

    /// The location matrices, valid for the locations passed to the latest
    /// [`Self::resolve_locations`].
    pub fn locations(&self) -> &LocationTransforms {
        &self.locations
    }

    #[cfg(test)]
    pub fn scene(&self) -> &Scene {
        &self.scene
    }
}
