use derive_more::Debug;

use massive_applications::{InstanceId, McpConfiguration, SlotShift};
use massive_instances::InstanceRoot;

use super::Direction;
use super::change::Zoom;
use crate::instance_store::InstanceKind;
use crate::projects::{
    LaunchProfileId, MatrixRect, NamedProject, ProjectId, ProjectSlot, ProjectSlots,
    SlotAssignment, SlotContent, SlotPosition,
};

/// The commands the desktop system can execute.
#[derive(Debug)]
pub enum DesktopCommand {
    /// Boxed, because a configuration command is far larger than every other command, which are
    /// mostly ids and directions. Unboxed, every command would be as large as this one.
    Configuration(Box<ConfigurationCommand>),
    /// Applies a configuration operation to the selection, which always contains the
    /// keyboard-focused slot. A key cannot know which slots the selection covers, so the desktop
    /// system builds the [`ConfigurationCommand`] the operation stands for (ADR 0024).
    ConfigureSelection(SelectionOperation),
    /// Present an instance under its launcher, spawning it if necessary.
    ///
    /// Boxed, because the instance root it may carry holds several scene handles with their values
    /// inline (ADR 0040). Unboxed, every command would be as large as this one.
    StartInstance(Box<StartInstance>),
    StopInstance(InstanceId),

    Navigate(Direction),
    /// Extends the slot selection by one slot in the direction (Shift+Cmd+arrow, ADR 0025).
    ExtendSelection(Direction),
    /// Selects all assigned slots of the project, around the focused slot (Cmd+A, ADR 0030).
    SelectAll(ProjectId),
    /// Collapses the selection to the focused slot (Esc, ADR 0030).
    CollapseSelection,
    /// Escapes the focused instance, launcher, or project by one level (Esc, Cmd+Esc, ADR 0031).
    Escape,

    Zoom(Zoom),
    /// Routes a fullscreen request to the focused instance or the native window.
    ToggleFullScreen,
}

/// A configuration operation a key applies to the selection, before the desktop system knows which
/// slots the selection covers (ADR 0024). Grouping, ungrouping, and moving act on the whole
/// selection. Adding and removing act on its keyboard-focused slot only. Each operation stands for
/// one [`ConfigurationCommand`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionOperation {
    /// Adds a default launcher right of the focused slot (Cmd+N).
    AddLauncher,
    /// Removes the focused launcher or nested project, if no instance runs anywhere below it
    /// (Cmd+Shift+W). Otherwise nothing is removed, so that a key press never quits running
    /// processes.
    Remove,
    /// Wraps the selected slots, or else the focused slot, into a new project (Cmd+G, ADR 0026).
    Group,
    /// Ungroups the focused nested project, or the project whose slots are all selected
    /// (Cmd+Shift+G, ADR 0026, ADR 0029).
    Ungroup,
    /// Moves the selected slots one slot in the direction, and the selection with them
    /// (Ctrl+Shift+Cmd+arrow, ADR 0033).
    Move(Direction),
}

impl From<ConfigurationCommand> for DesktopCommand {
    fn from(command: ConfigurationCommand) -> Self {
        Self::Configuration(command.into())
    }
}

impl From<StartInstance> for DesktopCommand {
    fn from(start: StartInstance) -> Self {
        Self::StartInstance(start.into())
    }
}

/// The payload of [`DesktopCommand::StartInstance`]: an instance to present under the launcher of
/// its `origin`.
///
/// When `root` is `None`, a fresh root is created and the instance is spawned. When `root` is
/// `Some`, the caller has already spawned the instance, so only presentation happens.
#[derive(Debug)]
pub struct StartInstance {
    pub origin: InstanceOrigin,
    pub instance: InstanceId,
    pub root: Option<InstanceRoot>,
    /// The instance kind (ADR 0014): an `Assistant` (`Shift+Cmd+T` or `Shift+Cmd+Enter`) carries
    /// its own temporary Full Screen Mode.
    pub kind: InstanceKind,
    /// With [`FocusIntent::Follow`], the instance takes the focus and the camera zooms to it.
    pub focus: FocusIntent,
}

/// Where a new instance takes its launcher and its parameters from.
///
/// Without it, a control would have to look up the parameters, which it does not hold. An assistant
/// takes only the launcher from it, and starts without parameters (ADR 0014).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstanceOrigin {
    /// The new instance starts with the parameters that the configuration has for this launcher.
    Launcher(LaunchProfileId),
    /// The new instance starts with the parameters that this one was started with.
    Instance(InstanceId),
}

/// What a removal does when instances run below the removed content. The keyboard and the tools
/// refuse it, so an agent stops the instances first (ADR 0036). The CLI's `remove` stops them,
/// because the user names what to remove (ADR 0024).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunningInstances {
    Refuse,
    Stop,
}

/// Whether a command that creates or moves content takes the keyboard focus there (ADR 0036). The
/// keyboard and the CLI follow, so the user lands on what they made. MCP keeps the focus and the
/// camera where they are, so an agent never pulls the user away. A focused target that a command
/// removes hands its focus on either way. The selection survives either way, unless the command
/// changes the slots of the project that holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusIntent {
    Follow,
    Keep,
}

/// Every operation a user can perform on the configuration (ADR 0024). A command names its slots
/// by ids and slot positions only. The keyboard, the CLI, and the boot replay turn what they
/// mean into these, and the desktop system plans each command in one place, together with where the
/// focus goes afterwards.
#[derive(Debug)]
pub enum ConfigurationCommand {
    /// Assigns slot content, displacing the assigned content according to `shift`.
    ///
    /// Assigning a project creates it, because there is no separate "add project" operation.
    AssignSlot {
        parent: ProjectId,
        slot: SlotPosition,
        content: SlotAssignment,
        shift: SlotShift,
    },
    /// Unassigns a slot. With [`RunningInstances::Refuse`], it is refused while instances run below
    /// the content, and with [`RunningInstances::Stop`], it stops them. When the focus was inside
    /// the content, it moves to the nearest assigned slot, or else to the hosting project
    /// (ADR 0029).
    ClearSlot {
        slot: ProjectSlot,
        shift: SlotShift,
        instances: RunningInstances,
    },
    /// Moves a slot's content to another slot, possibly in another project. Onto an assigned slot of
    /// the same project, it exchanges the two contents, so an issuer only names where the content
    /// goes. Contents of two projects are never exchanged.
    MoveSlot {
        source: ProjectSlot,
        dest: ProjectSlot,
    },
    /// Moves the `block`, a rectangle of `parent`'s matrix, one slot in `direction`. The contents in
    /// front of the block take the place it leaves, and at the matrix's edges nothing moves, so a
    /// move never grows the matrix (ADR 0033).
    MoveSlots {
        parent: ProjectId,
        block: MatrixRect,
        direction: Direction,
    },
    /// Pushes a slot's content one slot in `direction`, together with the contents in its way.
    PushSlot {
        slot: ProjectSlot,
        direction: Direction,
    },
    /// Assigns `content` right of the slot that `anchor` sits in, shifting the row. With
    /// [`FocusIntent::Follow`], it focuses the content, so that new content appears where the user
    /// works.
    AddNextTo {
        anchor: SlotContent,
        content: SlotAssignment,
        focus: FocusIntent,
    },
    /// Wraps `slots` into `into_project`, which takes their place in their project (ADR 0026). The
    /// issuer creates the project's id, as for [`ConfigurationCommand::AssignSlot`], so a tool can
    /// answer with it. With [`FocusIntent::Follow`], the focus stays and the slots are selected
    /// around it, so the slots must contain the focused slot. A lone grouped project hands the focus
    /// to the new project instead ([`when::grouping_focus`](crate::policy::when::grouping_focus)).
    Group {
        slots: ProjectSlots,
        into_project: NamedProject,
        focus: FocusIntent,
    },
    /// Moves the slots of a nested project into its parent's matrix and removes the project (ADR
    /// 0026). With [`FocusIntent::Follow`], it selects the ungrouped slots. An empty project is
    /// removed instead (ADR 0029).
    Ungroup {
        project: ProjectId,
        focus: FocusIntent,
    },
    SetStartupPath(Option<String>),
    /// Makes `project` an MCP root configured by `mcp`, or no MCP root when it is `None`
    /// (ADR 0036). Enabling, disabling, and changing the access scopes are all this command. It is
    /// refused when it would make the root project an MCP root or nest MCP roots.
    ConfigureMcp {
        project: ProjectId,
        mcp: Option<McpConfiguration>,
    },
}
