use massive_motion::Instant;
use massive_scene::{ChangedIds, Id, Location, RenderObjectChange, RenderSceneChange, Visual};

use crate::scene::structural_animations::StructuralAnimations;
use crate::scene::{LocationTransforms, Scene};
use crate::{CameraUpdate, TransactionManager, Version};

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
    /// The version the locations were last resolved at. Every change that can alter a resolved
    /// location or the set of locations to resolve creates a new version, so while it is current,
    /// resolving again would recompute nothing.
    resolved_at: Version,
}

impl SceneState {
    /// Apply one scene change batch and advance the structural animations to `animation_time`
    /// under `camera` (ADR 0050).
    ///
    /// Call it for every rendered frame, even without changes, so that animations keep moving. No
    /// expensive value computation is done here. Nothing creates a new version unless the scene
    /// change batch changes something or an animation moved.
    pub fn apply_changes(
        &mut self,
        changes: Vec<RenderSceneChange>,
        animation_time: Instant,
        camera: CameraUpdate,
    ) {
        // Whether a location or its transform changed, which can change an animation's target.
        let mut locations_changed = false;
        // After each location transition, a new version is created for the changes that follow it,
        // so a structural animation can tell whether its location was written after its transition.
        let mut change_version = LazyVersion::default();
        for change in changes {
            match change {
                RenderSceneChange::Object(change) => {
                    // Visuals carry no version, but a new visual may need a location that was never
                    // resolved, so a visual change creates the version as well.
                    let version = change_version.get_or_create(&mut self.transaction_manager);
                    match change {
                        RenderObjectChange::Transform(change) => {
                            locations_changed = true;
                            self.scene.apply_transform(change, version);
                        }
                        RenderObjectChange::Location(change) => {
                            locations_changed = true;
                            self.scene.apply_location(change, version);
                        }
                        RenderObjectChange::Visual(change) => {
                            self.changed_visuals.add(change.id());
                            self.scene.apply_visual(change);
                        }
                    }
                }
                RenderSceneChange::LocationTransition(transition) => {
                    locations_changed = true;
                    change_version = LazyVersion::default();
                    let version = self.transaction_manager.new_transaction().current_version();
                    self.animations.apply_transition(
                        &mut self.scene,
                        transition,
                        version,
                        camera.presented_view,
                    );
                }
            }
        }

        // An animation presence that changes takes the version of the changes since the latest
        // location transition, so a step that moves nothing creates no version and the locations
        // are not resolved again.
        let transaction_manager = &mut self.transaction_manager;
        self.animations.advance(
            &mut self.scene,
            locations_changed,
            animation_time,
            camera,
            &mut || change_version.get_or_create(transaction_manager),
        );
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

/// A new version that is created only when a change first needs one, so a pass that changes
/// nothing keeps the current version.
#[derive(Debug, Default)]
struct LazyVersion(Option<Version>);

impl LazyVersion {
    /// Returns the version, and creates it in `transactions` on first use.
    fn get_or_create(&mut self, transactions: &mut TransactionManager) -> Version {
        *self
            .0
            .get_or_insert_with(|| transactions.new_transaction().current_version())
    }
}
