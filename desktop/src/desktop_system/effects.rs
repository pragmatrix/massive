//! The desktop's effects: the work that a transaction's changes make necessary, the kinds whose
//! results each of them reads, and the task-local through which the desktop marks them (ADR 0043).

use std::cell::RefCell;
use std::sync::LazyLock;

use strum::{EnumDiscriminants, VariantArray};
use tokio::task_local;

use crate::effect_scheduler::{self, Effect, EffectGraph, EffectKind, PendingEffects};
use crate::projects::ProjectId;

/// Work that a transaction's changes make necessary (ADR 0043). Its kind, `DesktopEffectKind`, is
/// generated from the variants, so the two never drift apart.
#[derive(Debug, Clone, PartialEq, Eq, Hash, EnumDiscriminants)]
#[strum_discriminants(name(DesktopEffectKind), derive(VariantArray))]
pub enum DesktopEffect {
    /// Refreshes the shared column counts after configuration changes edited the project's slots,
    /// or drops the counts of a project they removed (ADR 0035).
    RefreshColumnCount(ProjectId),
    /// Refreshes the MCP indicators of the project and everything below it, after configuration
    /// changes may have changed them (ADR 0036).
    RefreshMcpIndicators(ProjectId),
    /// Shows the zoom level indicator for the focused target, except in setup transactions
    /// (ADR 0018).
    ShowZoomLevel,
    /// Lays out what changed, and gives the controls their new sizes.
    Layout,
    /// Resolves the camera's desired view, once layout has run.
    UpdateDesiredCamera,
    /// Moves the presented camera toward the desired view in the transaction's camera mode.
    SynchronizeCamera,
    /// Moves the hover outline to the pointer focus, or to the keyboard focus or selection.
    UpdateHover,
    /// Asks the host to set the opposite of the window's recorded fullscreen state.
    SetWindowFullScreen,
    /// Asks the host to close the tool connections bound to the MCP root (ADR 0036).
    AnnounceMcpRoot(ProjectId),
    /// Asks the host to persist the configuration, except in setup transactions (ADR 0013).
    PersistConfiguration,
}

impl EffectKind for DesktopEffectKind {
    const ALL: &'static [Self] = Self::VARIANTS;

    fn index(self) -> usize {
        self as usize
    }

    /// The order of the desktop's effects follows from these reads alone (ADR 0043).
    fn reads(self) -> &'static [Self] {
        use DesktopEffectKind::*;
        match self {
            RefreshColumnCount | RefreshMcpIndicators | ShowZoomLevel => &[],
            // A matrix lays out its column count, and a header measures its MCP indicator text.
            Layout => &[RefreshColumnCount, RefreshMcpIndicators],
            // The camera frames the focus where it was laid out. Setting the selection marks it,
            // because the camera keeps the selection in view (ADR 0032).
            UpdateDesiredCamera => &[Layout],
            SynchronizeCamera => &[UpdateDesiredCamera],
            // The outline surrounds what was laid out. Changes of the selection and the focus mark
            // it directly.
            UpdateHover => &[Layout],
            SetWindowFullScreen | AnnounceMcpRoot | PersistConfiguration => &[],
        }
    }
}

impl Effect for DesktopEffect {
    type Kind = DesktopEffectKind;

    fn kind(&self) -> DesktopEffectKind {
        self.into()
    }

    fn without_subject(kind: DesktopEffectKind) -> Option<Self> {
        use DesktopEffectKind::*;
        match kind {
            ShowZoomLevel => Some(Self::ShowZoomLevel),
            UpdateDesiredCamera => Some(Self::UpdateDesiredCamera),
            SynchronizeCamera => Some(Self::SynchronizeCamera),
            Layout => Some(Self::Layout),
            UpdateHover => Some(Self::UpdateHover),
            SetWindowFullScreen => Some(Self::SetWindowFullScreen),
            PersistConfiguration => Some(Self::PersistConfiguration),
            RefreshColumnCount | RefreshMcpIndicators | AnnounceMcpRoot => None,
        }
    }
}

impl DesktopEffect {
    /// Marks this effect in the current transaction (ADR 0043).
    pub fn mark(self) {
        effect_scheduler::mark(&PENDING, self);
    }
}

task_local! {
    static PENDING: RefCell<PendingEffects<DesktopEffect>>;
}

/// Built by the first transaction, the desktop's setup at startup, so a cycle in the reads panics
/// there.
static GRAPH: LazyLock<EffectGraph<DesktopEffect>> = LazyLock::new(EffectGraph::new);

/// Runs `f` as one transaction, in which the desktop's effects can be marked.
pub fn scope<R>(f: impl FnOnce() -> R) -> R {
    effect_scheduler::scope(&PENDING, &GRAPH, f)
}

/// Handles the pending effects of the current transaction until none are pending.
pub fn run(handle: impl FnMut(DesktopEffect) -> anyhow::Result<()>) -> anyhow::Result<()> {
    effect_scheduler::run(&PENDING, handle)
}
