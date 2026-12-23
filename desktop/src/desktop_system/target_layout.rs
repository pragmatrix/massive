use anyhow::Result;

use massive_applications::{InstanceId, ViewId};
use massive_geometry::{SizePx, Transform, TransformedRect};
use massive_layout::{ChildPlacement, MeasuredLayout};

use super::DesktopTarget;
use super::topology::DesktopTopology;
use crate::OrderedHierarchy;
use crate::instance_presenter::InstanceTitleBarMetrics;
use crate::instance_store::InstanceStore;
use crate::projects::{RuntimeConfiguration, SharedColumnCounts};

/// How a presenter's parts are measured, placed and applied (ADR 0022).
pub trait TargetLayout {
    /// `()` for presenters that are a single part.
    type Part: Copy;

    fn measure(
        &self,
        part: Self::Part,
        context: &LayoutContext,
        children: &[MeasuredLayout<2>],
    ) -> MeasuredLayout<2>;

    /// Writes one placement per child into the slots of `children`.
    fn place_children(
        &self,
        part: Self::Part,
        context: &LayoutContext,
        children: ChildPlacement<'_, Transform, 2>,
    );

    /// Whether a keyboard-focus change inside `part` re-runs its layout.
    fn relayouts_on_focus(&self, _part: Self::Part, _context: &LayoutContext) -> bool {
        false
    }

    /// Sets the placement of `part`. A presenter that animates its placement animates to it,
    /// unless a snap scope is open.
    fn set_placement(
        &mut self,
        part: Self::Part,
        placement: TransformedRect,
        visible: bool,
    ) -> Result<AppliedPlacement>;
}

/// The values layout reads beside the aggregates: the default view size, the window size, and the
/// instance layout treats as focused.
#[derive(Debug, Clone, Copy)]
pub struct LayoutInputs {
    pub default_view_size: SizePx,
    pub window_size: SizePx,
    /// The instance layout treats as focused, `None` when no instance is focused. Layout reads the
    /// layout focus here, not the live keyboard focus (ADR 0002).
    pub focused_instance: Option<InstanceId>,
}

/// What measuring and placing read beyond the presenter itself.
#[derive(Debug)]
pub struct LayoutContext<'a> {
    pub hierarchy: &'a OrderedHierarchy<DesktopTarget>,
    pub configuration: &'a RuntimeConfiguration,
    pub instances: &'a InstanceStore,
    /// How many columns each project's matrix lays out (ADR 0035).
    pub shared_column_counts: &'a SharedColumnCounts,
    pub default_view_size: SizePx,
    pub window_size: SizePx,
    /// The instance that holds the layout focus (ADR 0002), not the live keyboard focus. A visor
    /// expands while one of its instances holds it.
    pub focused_instance: Option<InstanceId>,
    pub title_bar_metrics: InstanceTitleBarMetrics,
}

impl<'a> LayoutContext<'a> {
    pub fn topology(&self) -> DesktopTopology<'a> {
        DesktopTopology::new(self.configuration, self.instances)
    }
}

/// What applying a placement asks of the system beyond the scene update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppliedPlacement {
    Applied,
    /// The view presents at a new size, which its application must learn.
    ViewResized {
        view: ViewId,
        size: SizePx,
    },
}
