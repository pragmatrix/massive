mod launcher_face;
mod visor;

use indexmap::IndexMap;
use uuid::Uuid;

use massive_applications::{InstanceId, InstanceParameters, ViewEvent};
use massive_controls::prelude::*;
use massive_geometry::TransformedBox;
use massive_layout::{LayerRole, LayerSizing, Layered};

use launcher_face::LauncherFace;
use visor::Visor;

use super::InstanceControl;
use crate::desktop_system::change::Zoom;
use crate::desktop_system::{
    Commands, DesktopCommand, DesktopTarget, FocusIntent, KeyContext, KeyHandler, KeyInput,
    KeyOutcome, McpActivation, SelectionOperation, Shortcut, StartInstance,
};
use crate::instance_store::InstanceKind;
use crate::policy::when::{self, PressingCommandEnter};
use crate::projects::{LaunchProfileId, Params};

/// Shows a launcher and its running instances.
///
/// The instances stand on a visor in front of the launcher's face, which fades out behind them.
#[derive(Debug)]
pub struct LauncherControl {
    id: LaunchProfileId,
    /// The visor on top of the face, which gives both its size.
    item: Arrangement<Layered>,
    face: LauncherFace,
    visor: Arrangement<Visor>,
    /// In the order they have on the visor.
    instances: IndexMap<InstanceId, InstanceControl>,
}

impl LauncherControl {
    pub fn new(
        id: LaunchProfileId,
        name: &str,
        mcp_activation: McpActivation,
        slot_extent: SizePx,
    ) -> Self {
        let mut face = LauncherFace::new(name, mcp_activation.launcher_background(), slot_extent);
        face.layout_item_mut()
            .set_hit_target(DesktopTarget::Launcher(id));
        let mut visor = Arrangement::new(Visor::default());

        let mut item = Arrangement::new(Layered::new(LayerSizing::PrimaryChild));
        item.insert_at(0.into(), face.layout_item_mut(), LayerRole::Primary);
        item.insert_at(1.into(), &mut visor, LayerRole::Other);

        Self {
            id,
            item,
            face,
            visor,
            instances: IndexMap::new(),
        }
    }

    pub fn id(&self) -> LaunchProfileId {
        self.id
    }

    pub fn layout_item_mut(&mut self) -> &mut LayoutItem {
        &mut self.item
    }

    pub fn instance(&self, instance: InstanceId) -> Option<&InstanceControl> {
        self.instances.get(&instance)
    }

    pub fn instance_mut(&mut self, instance: InstanceId) -> Option<&mut InstanceControl> {
        self.instances.get_mut(&instance)
    }

    pub fn instances(&self) -> impl ExactSizeIterator<Item = InstanceId> {
        self.instances.keys().copied()
    }

    pub fn instances_mut(&mut self) -> impl Iterator<Item = (InstanceId, &mut InstanceControl)> {
        self.instances
            .iter_mut()
            .map(|(&id, control)| (id, control))
    }

    /// Adds an instance at `position` on the visor. The first one hides the launcher's face.
    ///
    /// It animates in from `originator`, the layout item of the instance it was started from.
    pub fn insert_instance(
        &mut self,
        position: usize,
        instance: InstanceId,
        mut control: InstanceControl,
        originator: Option<LayoutItemRef>,
    ) {
        if let Some(entry) = originator.and_then(|originator| self.entry_from(originator, &control))
        {
            control.layout_item_mut().set_entry(entry);
        }
        self.visor
            .insert_at(position.into(), control.layout_item_mut(), instance);
        if self.instances.is_empty() {
            self.face.fade_out();
        }
        let replaced = self.instances.shift_insert(position, instance, control);
        assert!(replaced.is_none(), "an instance is added once");
    }

    /// Removes an instance that has ended. The launcher's face shows again after the last one.
    pub fn remove_instance(&mut self, instance: InstanceId) {
        self.instances
            .shift_remove(&instance)
            .expect("a removed instance is on its launcher's visor");
        if self.instances.is_empty() {
            self.face.fade_in();
        }
    }

    /// Returns the instance set with [`Self::set_center_instance`], or `None` after it was removed.
    pub fn center_instance(&self) -> Option<InstanceId> {
        self.read_visor(Visor::center_instance)
    }

    pub fn is_expanded(&self) -> bool {
        self.read_visor(Visor::is_expanded)
    }

    fn read_visor<R>(&self, read: impl FnOnce(&Visor) -> R) -> R {
        self.visor
            .read(|visor, _| read(visor))
            .expect("a layout run has measured every instance")
    }

    /// Sets the instance that the visor turns to the front.
    pub fn set_center_instance(&mut self, instance: InstanceId) {
        self.visor
            .update(|visor| visor.set_center_instance(instance));
    }

    /// Shows all instances on the visor's arc, or only its center instance.
    pub fn set_expanded(&mut self, expanded: bool) {
        self.visor.update(|visor| visor.set_expanded(expanded));
    }

    pub fn set_slot_extent(&mut self, slot_extent: SizePx) {
        self.face.set_slot_extent(slot_extent);
    }

    /// Shows a changed MCP activation (ADR 0036).
    pub fn set_mcp_activation(&mut self, mcp_activation: McpActivation) {
        self.face
            .set_background_color(mcp_activation.launcher_background());
    }

    /// Processes an event on the launcher's face. A click there starts an instance.
    pub fn process(&mut self, event: ViewEvent, params: &Params) -> Commands {
        // The face detects a click from the events before it, so it gets every event, also while
        // instances cover it.
        match self.face.detect_click(event) {
            Some(modifiers) if self.instances.is_empty() => {
                let kind = InstanceKind::from_modifiers(modifiers);
                self.start_instance(kind, params).into()
            }
            _ => Commands::Empty,
        }
    }

    /// Returns the entry that lets `new_instance` animate in from the box of `originator`.
    ///
    /// Returns `None` when no layout run has placed `originator` or this visor yet.
    fn entry_from(
        &self,
        originator: LayoutItemRef,
        new_instance: &InstanceControl,
    ) -> Option<Entry> {
        let visor = self.visor.to_ref().target_box()?.bounds;
        let originator = originator.target_box()?.bounds;

        // The two sizes differ when only one of them is in Full Screen Mode, so the new instance
        // starts as large as fits into the originator.
        let size = new_instance.size();
        let (new, old) = (Vector3::from(size), Vector3::from(originator.size));
        let fit = Transform::from_scale((old.x / new.x).min(old.y / new.y));
        let on_visor = visor.pivoted_at_origin().inverse() * originator.transform * fit;
        Some(Entry::From(Box::new(
            TransformedBox::new(on_visor, size).pivoted_at_origin(),
        )))
    }

    /// An assistant starts plain, without the launcher's configured parameters (ADR 0014).
    fn start_instance(&self, kind: InstanceKind, params: &Params) -> DesktopCommand {
        let parameters = match kind {
            InstanceKind::Primary => params.clone(),
            InstanceKind::Assistant => InstanceParameters::new(),
        };

        StartInstance {
            launcher: self.id,
            instance: Uuid::new_v4().into(),
            root: None,
            parameters,
            kind,
            focus: FocusIntent::Follow,
        }
        .into()
    }
}

impl Control for LauncherControl {
    fn layout_item(&self) -> &LayoutItem {
        &self.item
    }

    fn apply_layout(&mut self, resizes: &mut Resizes) {
        if !resizes.affects(&self.item) {
            return;
        }
        self.face.apply_layout(resizes);
        if resizes.affects(&self.visor) {
            for instance in self.instances.values_mut() {
                instance.apply_layout(resizes);
            }
        }
    }
}

/// The launcher starts an instance on Enter and Cmd+T, but only when it is itself the keyboard
/// focus. Keys passing through to an instance of this launcher are not meant for it.
///
/// Cmd+Enter zooms to the launcher first and starts only once the camera is there.
impl KeyHandler for LauncherControl {
    fn handle_key(&self, input: &KeyInput, context: &KeyContext<'_>) -> KeyOutcome {
        if !context.is_focused {
            return KeyOutcome::Pass;
        }

        match Shortcut::from_input(input) {
            Some(Shortcut::CommandEnter) => {
                match when::pressing_command_enter(context.fully_zoomed_in) {
                    PressingCommandEnter::Act => {}
                    PressingCommandEnter::ZoomFirst => {
                        return KeyOutcome::Consumed(DesktopCommand::Zoom(Zoom::Enter).into());
                    }
                }
            }
            Some(Shortcut::RemoveSlot) => {
                let command = DesktopCommand::ConfigureSelection(SelectionOperation::Remove);
                return KeyOutcome::Consumed(command.into());
            }
            Some(Shortcut::Enter | Shortcut::StartInstance) => {}
            _ => return KeyOutcome::Pass,
        }

        let kind = InstanceKind::from_modifiers(input.modifiers);
        let params = &context.topology.configuration[self.id].params;
        KeyOutcome::Consumed(self.start_instance(kind, params).into())
    }
}
