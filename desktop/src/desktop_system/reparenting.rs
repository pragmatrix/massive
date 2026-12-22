//! Re-parenting moves slot content into the matrix of another project. The content keeps
//! everything below it, its running instances, and the keyboard focus. On screen, it animates from
//! its old place to its new one.

use anyhow::Result;

use super::effects::DesktopEffect;
use super::{Aggregates, DesktopTarget};
use crate::projects::{ProjectId, SlotContent};

/// Moves `content` into the matrix of `project`, in the hierarchy and in the scene. The
/// configuration already has it there.
///
/// The presenter's placement transform is relative to its matrix, so the presenter hangs under the
/// matrix it now belongs to. Instances and nested slots hang under the presenter and follow it. The
/// presenter animates from where it is shown, unless a snap scope is open (ADR 0050).
pub fn apply(content: SlotContent, project: ProjectId, aggregates: &mut Aggregates) -> Result<()> {
    let under = DesktopTarget::matrix(project);
    aggregates
        .hierarchy
        .reparent(&content.target(), under.clone())?;

    let matrix = aggregates.project_matrix_location(project).id();
    aggregates
        .slot_content_location_mut(content)
        .reparent(matrix);

    DesktopEffect::Measure(under).mark();
    Ok(())
}
