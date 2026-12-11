//! The `when` rules decide the desktop's exceptional behaviors (ADR 0029).
//!
//! Each rule is named after its situation and is a pure function of the facts its caller passes in.

use crate::desktop_system::{Direction, FocusIntent, KeyFocus};
use crate::policy::constants;
use crate::projects::Project;

/// Whether a launcher or a nested project may be removed, by the keyboard, the CLI or a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemovingSlotContent {
    Remove,
    /// A removal never quits running processes. They are stopped first, one by one, so stopping
    /// work is always a deliberate step.
    KeepWhileInstancesRun,
}

#[must_use]
pub fn removing_slot_content(instances_run_below: bool) -> RemovingSlotContent {
    if instances_run_below {
        return RemovingSlotContent::KeepWhileInstancesRun;
    }
    RemovingSlotContent::Remove
}

/// Where the focus goes when slots are grouped into a new project (ADR 0026).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupingFocus {
    /// The focus stays, and a selection in the grouped slots' matrix collapses (ADR 0025).
    Keep,
    /// The focus stays on its content, and the selection covers the grouped slots around it.
    SelectGroupedSlots,
    /// The new project takes the focus.
    MoveToNewProject,
}

/// A lone grouped project gives the focus to the new project, so that Cmd+Shift+G undoes the
/// grouping. With the focus left on the grouped project, nothing would count as extended, and
/// Cmd+Shift+G would ungroup the focused project instead of the new one (ADR 0029).
#[must_use]
pub fn grouping_focus(intent: FocusIntent, grouping_lone_project: bool) -> GroupingFocus {
    match intent {
        FocusIntent::Keep => GroupingFocus::Keep,
        FocusIntent::Follow if grouping_lone_project => GroupingFocus::MoveToNewProject,
        FocusIntent::Follow => GroupingFocus::SelectGroupedSlots,
    }
}

/// What Cmd+Shift+G does (ADR 0026).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ungrouping {
    UngroupFocusedProject,
    /// The project whose slots are all selected.
    UngroupSelectedProject,
    /// The user sees which slots move.
    RefuseUnlessFocusedOrFullySelected,
}

/// An extended selection is deliberate, so when it covers its whole project,
/// that project wins over a focused one.
#[must_use]
pub fn ungrouping(
    focus_on_project: bool,
    selection_covers_project: bool,
    selection_extended: bool,
) -> Ungrouping {
    if selection_covers_project && (selection_extended || !focus_on_project) {
        return Ungrouping::UngroupSelectedProject;
    }
    if focus_on_project {
        return Ungrouping::UngroupFocusedProject;
    }
    Ungrouping::RefuseUnlessFocusedOrFullySelected
}

/// How a nested project is ungrouped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UngroupingProject {
    MoveSlotsOut,
    /// An empty project has no slots to move.
    RemoveProject,
    /// Ungrouping would dissolve the MCP settings the user made deliberately, so MCP has to be
    /// disabled first (ADR 0036). Removing the project stays allowed, because it deletes the
    /// project and its settings explicitly.
    RefuseWhileMcpRoot,
}

#[must_use]
pub fn ungrouping_project(project: &Project) -> UngroupingProject {
    if project.mcp.is_some() {
        return UngroupingProject::RefuseWhileMcpRoot;
    }
    if project.slots().is_empty() {
        return UngroupingProject::RemoveProject;
    }
    UngroupingProject::MoveSlotsOut
}

/// Whether a command may nest projects as deep as it would.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NestingProjects {
    Allow,
    /// A deeper configuration might not load again (see
    /// [`constants::configuration::MAX_PROJECT_DEPTH`]).
    RefuseTooDeep,
}

/// `deepest_project` is the depth of the deepest project after the command, counted from the root
/// project, or `None` when the command nests no project deeper.
#[must_use]
pub fn nesting_projects(deepest_project: Option<usize>) -> NestingProjects {
    if deepest_project.is_some_and(|depth| depth > constants::configuration::MAX_PROJECT_DEPTH) {
        return NestingProjects::RefuseTooDeep;
    }
    NestingProjects::Allow
}

/// Where the focus goes when a project's slots move out of it (ADR 0026, ADR 0036).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UngroupingFocus {
    /// The focus moves to a corner of the ungrouped slots, and the selection covers them.
    MoveToUngroupedSlots,
    Keep,
}

/// The focus cannot stay on the project that ungrouping removes, so it moves even when the command
/// keeps the focus.
#[must_use]
pub fn ungrouping_focus(intent: FocusIntent, focus_on_project: bool) -> UngroupingFocus {
    match intent {
        FocusIntent::Keep if !focus_on_project => UngroupingFocus::Keep,
        FocusIntent::Keep | FocusIntent::Follow => UngroupingFocus::MoveToUngroupedSlots,
    }
}

/// What Esc and Cmd+Esc do (ADR 0030, ADR 0031).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PressingEscape {
    /// An extended selection collapses before anything is escaped (ADR 0030).
    CollapseSelection,
    /// Escapes the focused instance, launcher, or project by one level.
    Escape,
    /// Applications use Esc themselves, for example to leave vim's insert mode.
    PassToApplication,
}

/// Cmd+Esc is the desktop's Esc, so it also escapes an instance, while plain Esc stays with the
/// instance's application.
#[must_use]
pub fn pressing_escape(with_command: bool, focus: KeyFocus) -> PressingEscape {
    match focus {
        KeyFocus::Instance if with_command => PressingEscape::Escape,
        KeyFocus::Instance => PressingEscape::PassToApplication,
        KeyFocus::ExtendedSelection => PressingEscape::CollapseSelection,
        KeyFocus::Desktop => PressingEscape::Escape,
    }
}

/// Where Ctrl+Cmd+F goes (ADR 0014).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TogglingFullScreen {
    /// Enter or leave native window fullscreen.
    Window,
    /// Toggle the Full Screen Mode of the keyboard-focused instance.
    Mode,
}

#[must_use]
pub fn toggling_full_screen(
    window_is_fullscreen: bool,
    fully_in_on_instance: bool,
) -> TogglingFullScreen {
    if window_is_fullscreen && fully_in_on_instance {
        TogglingFullScreen::Mode
    } else {
        TogglingFullScreen::Window
    }
}

/// What the desktop does with a window size the window system reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResizingWindow {
    Resize,
    /// A window without area, such as a minimized one, keeps the layout of its last size, because
    /// a title bar cannot be laid out into no width.
    KeepLastSize,
}

/// `empty` tells whether the reported size has no width or no height.
#[must_use]
pub fn resizing_window(empty: bool) -> ResizingWindow {
    if empty {
        ResizingWindow::KeepLastSize
    } else {
        ResizingWindow::Resize
    }
}

/// What Cmd+Enter on an instance or a launcher does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PressingCommandEnter {
    Act,
    /// The user sees what the next Cmd+Enter acts on.
    ZoomFirst,
}

#[must_use]
pub fn pressing_command_enter(fully_zoomed_in: bool) -> PressingCommandEnter {
    if fully_zoomed_in {
        return PressingCommandEnter::Act;
    }
    PressingCommandEnter::ZoomFirst
}

/// What the load does with a configuration that defines no launcher (ADR 0012).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadingWithoutLauncher {
    /// The session needs a launcher to boot into.
    AddDefaultLauncher,
}

#[must_use]
pub fn loading_without_launcher() -> LoadingWithoutLauncher {
    LoadingWithoutLauncher::AddDefaultLauncher
}

/// What a persist does when the configuration file on disk does not load (ADR 0037).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PersistingOverUnloadableFile {
    /// A file that does not load is a hand edit in progress, which a write would destroy. The
    /// changes stay unsaved until the file loads again, and the next persist then writes them all.
    KeepFile,
}

#[must_use]
pub fn persisting_over_unloadable_file() -> PersistingOverUnloadableFile {
    PersistingOverUnloadableFile::KeepFile
}

/// Which launcher the session boots into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Booting {
    StartupLauncher,
    /// A renamed or removed startup launcher never stops the boot.
    FirstLauncher,
}

#[must_use]
pub fn booting(startup_resolves: bool) -> Booting {
    if startup_resolves {
        return Booting::StartupLauncher;
    }
    Booting::FirstLauncher
}

/// A candidate for the keyboard focus after the focused instance stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstanceSuccessor {
    /// The instance before it on the visor.
    Previous,
    /// The instance after it on the visor.
    Next,
    Launcher,
}

/// The candidates in order of preference. The first that exists takes the focus.
#[must_use]
pub fn stopping_focused_instance() -> [InstanceSuccessor; 3] {
    [
        InstanceSuccessor::Previous,
        InstanceSuccessor::Next,
        InstanceSuccessor::Launcher,
    ]
}

/// A candidate for the keyboard focus after the focused slot is cleared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotSuccessor {
    Neighbor(Direction),
    HostingProject,
}

/// The candidates in order of preference. The first that exists takes the focus.
#[must_use]
pub fn clearing_focused_slot() -> [SlotSuccessor; 5] {
    [
        SlotSuccessor::Neighbor(Direction::Right),
        SlotSuccessor::Neighbor(Direction::Left),
        SlotSuccessor::Neighbor(Direction::Down),
        SlotSuccessor::Neighbor(Direction::Up),
        SlotSuccessor::HostingProject,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn esc_belongs_to_an_instance_and_collapses_a_selection_before_it_escapes() {
        assert_eq!(
            pressing_escape(false, KeyFocus::Instance),
            PressingEscape::PassToApplication
        );
        assert_eq!(
            pressing_escape(true, KeyFocus::Instance),
            PressingEscape::Escape
        );
        for with_command in [false, true] {
            assert_eq!(
                pressing_escape(with_command, KeyFocus::ExtendedSelection),
                PressingEscape::CollapseSelection
            );
            assert_eq!(
                pressing_escape(with_command, KeyFocus::Desktop),
                PressingEscape::Escape
            );
        }
    }

    #[test]
    fn an_extended_selection_over_its_whole_project_outranks_the_focused_project() {
        assert_eq!(
            ungrouping(true, true, false),
            Ungrouping::UngroupFocusedProject
        );
        assert_eq!(
            ungrouping(true, true, true),
            Ungrouping::UngroupSelectedProject
        );
        assert_eq!(
            ungrouping(true, false, true),
            Ungrouping::UngroupFocusedProject
        );
        assert_eq!(
            ungrouping(false, true, false),
            Ungrouping::UngroupSelectedProject
        );
        assert_eq!(
            ungrouping(false, false, true),
            Ungrouping::RefuseUnlessFocusedOrFullySelected
        );
    }
}
