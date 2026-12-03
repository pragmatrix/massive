//! Re-parenting moves slot content into the matrix of another project. The content keeps
//! everything below it, its running instances, and the keyboard focus. On screen, it animates from
//! its old place to its new one.
//!
//! A re-parent is planned into a `TopologyChange::Reparent`, and applying that change moves the
//! content under the new matrix.

use anyhow::Result;

use super::change::{Changes, DesktopChange, TopologyChange};
use super::effects::DesktopEffect;
use super::{Aggregates, DesktopTarget, ProjectPart};
use crate::projects::{ProjectId, RuntimeConfiguration, SlotContent, SlotPosition};

/// Returns the topology change for slot content that moves from `source` into the matrix of
/// `dest_parent`, either by a `MoveSlot` or by grouping. In the topology, the children of a matrix
/// are its slots, so content that moves to another project needs a new topology parent. A move
/// within one matrix needs no change.
pub fn plan(
    (source_parent, source_slot): (ProjectId, SlotPosition),
    dest_parent: ProjectId,
    configuration: &RuntimeConfiguration,
) -> Changes {
    if source_parent == dest_parent {
        return Changes::Empty;
    }
    let content = configuration
        .content_at(source_parent, source_slot)
        .expect("a movable slot has content");
    DesktopChange::Topology(TopologyChange::Reparent {
        what: content.target(),
        under: DesktopTarget::matrix(dest_parent),
    })
    .into()
}

/// Moves `what` into the matrix `under`, in the hierarchy and in the scene.
///
/// The presenter's placement transform is relative to its matrix, so the presenter hangs under the
/// matrix it now belongs to. Instances and nested slots hang under the presenter and follow it. The
/// presenter flies from where it is shown (ADR 0050).
pub fn apply(what: DesktopTarget, under: DesktopTarget, aggregates: &mut Aggregates) -> Result<()> {
    let DesktopTarget::Project(parent, ProjectPart::Matrix) = under else {
        panic!("slot content is re-parented under a matrix: {under:?}");
    };
    aggregates.hierarchy.reparent(&what, under.clone())?;

    let matrix = aggregates.project_matrix_location(parent).id();
    match slot_content(&what) {
        SlotContent::Launcher(launcher) => aggregates
            .launchers
            .get_mut(&launcher)
            .expect("re-parented slot content has a presenter")
            .reparent(matrix),
        SlotContent::Project(project) => aggregates
            .projects
            .get_mut(&project)
            .expect("re-parented slot content has a presenter")
            .reparent(matrix),
    }

    DesktopEffect::Measure(under).mark();
    Ok(())
}

fn slot_content(target: &DesktopTarget) -> SlotContent {
    match target {
        DesktopTarget::Launcher(launcher) => SlotContent::Launcher(*launcher),
        DesktopTarget::Project(project, ProjectPart::Project) => SlotContent::Project(*project),
        _ => panic!("only slot content is re-parented: {target:?}"),
    }
}
