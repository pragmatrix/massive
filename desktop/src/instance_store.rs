//! The running instances: which launcher each belongs to, how it was started, and the view it
//! shows. How an instance looks on the desktop is up to its presenter.

use std::collections::HashMap;
use std::ops::Index;

use winit::keyboard::ModifiersState;

use massive_applications::{InstanceId, InstanceParameters, ViewId};
use massive_renderer::RenderPacing;

use crate::projects::{FullScreenMode, LaunchProfileId, RuntimeConfiguration};
use crate::view_state::ViewState;

/// The state of every running instance, and the order in which each launcher shows its own.
#[derive(Debug, Default)]
pub struct InstanceStore {
    states: HashMap<InstanceId, InstanceState>,
    /// A launcher without running instances has no entry.
    launchers: HashMap<LaunchProfileId, LauncherInstances>,
}

/// The running instances of one launcher.
#[derive(Debug, Default)]
struct LauncherInstances {
    /// From left to right on the visor.
    ordered: Vec<InstanceId>,
    /// `None` until one of the instances had the focus, and again once that one has stopped.
    center: Option<InstanceId>,
}

impl InstanceStore {
    /// Adds a started `instance` to its launcher, in front of the one that stands at `position`.
    ///
    /// Panics when the instance is already running, or when `position` is greater than the number
    /// of instances the launcher has.
    pub fn insert(&mut self, instance: InstanceId, position: usize, state: InstanceState) {
        self.launchers
            .entry(state.launcher)
            .or_default()
            .ordered
            .insert(position, instance);
        let replaced = self.states.insert(instance, state);
        assert!(replaced.is_none(), "{instance:?} is already running");
    }

    /// Removes a stopped `instance`. Panics when it was not running.
    pub fn remove(&mut self, instance: InstanceId) {
        let state = self
            .states
            .remove(&instance)
            .unwrap_or_else(|| panic!("{instance:?} is not running"));
        let siblings = self
            .launchers
            .get_mut(&state.launcher)
            .expect("the launcher of a running instance has an entry");
        siblings.ordered.retain(|other| *other != instance);
        if siblings.center == Some(instance) {
            siblings.center = None;
        }
        if siblings.ordered.is_empty() {
            self.launchers.remove(&state.launcher);
        }
    }

    pub fn get(&self, instance: InstanceId) -> Option<&InstanceState> {
        self.states.get(&instance)
    }

    pub fn get_mut(&mut self, instance: InstanceId) -> Option<&mut InstanceState> {
        self.states.get_mut(&instance)
    }

    /// Returns all running instances, in no particular order.
    pub fn iter(&self) -> impl Iterator<Item = (InstanceId, &InstanceState)> {
        self.states
            .iter()
            .map(|(instance, state)| (*instance, state))
    }

    /// Returns the running instances of `launcher`, from left to right on its visor.
    pub fn of_launcher(&self, launcher: LaunchProfileId) -> &[InstanceId] {
        self.launchers
            .get(&launcher)
            .map(|instances| instances.ordered.as_slice())
            .unwrap_or_default()
    }

    /// Returns the instance the visor of `launcher` centers on and keeps visible while it is
    /// collapsed.
    ///
    /// `None` when none of its instances has had the focus yet, or when the one that had it last
    /// has stopped.
    pub fn center_visor_instance(&self, launcher: LaunchProfileId) -> Option<InstanceId> {
        self.launchers.get(&launcher)?.center
    }

    /// Makes the running `instance` the center of its launcher's visor.
    pub fn set_center_visor_instance(&mut self, instance: InstanceId) {
        let launcher = self[instance].launcher;
        self.launchers
            .get_mut(&launcher)
            .expect("the launcher of a running instance has an entry")
            .center = Some(instance);
    }
}

impl Index<InstanceId> for InstanceStore {
    type Output = InstanceState;

    fn index(&self, instance: InstanceId) -> &InstanceState {
        self.get(instance)
            .unwrap_or_else(|| panic!("{instance:?} is not running"))
    }
}

/// What the desktop knows about a running instance beyond how it looks.
#[derive(Debug)]
pub struct InstanceState {
    /// Never changes, because the store orders the instances by launcher.
    launcher: LaunchProfileId,
    /// What the instance was started with. An instance started from it inherits them.
    pub parameters: InstanceParameters,
    pub full_screen: InstanceFullScreen,
    pub pacing: RenderPacing,
    /// `None` until the application creates its view, and after it destroyed it.
    pub view: Option<ViewState>,
}

impl InstanceState {
    /// Creates the state of an instance that starts now and shows no view yet.
    pub fn new(
        launcher: LaunchProfileId,
        parameters: InstanceParameters,
        kind: InstanceKind,
    ) -> Self {
        Self {
            launcher,
            parameters,
            full_screen: kind.into(),
            pacing: RenderPacing::default(),
            view: None,
        }
    }

    pub fn launcher(&self) -> LaunchProfileId {
        self.launcher
    }

    /// Returns the instance's kind (ADR 0014): an assistant carries its own temporary mode, a
    /// primary instance presents in its launcher's mode.
    pub fn kind(&self) -> InstanceKind {
        match self.full_screen {
            InstanceFullScreen::Primary => InstanceKind::Primary,
            InstanceFullScreen::Assistant(_) => InstanceKind::Assistant,
        }
    }

    /// Returns the mode the instance presents in.
    ///
    /// An assistant has a temporary mode of its own. A primary instance presents in the mode of its
    /// launcher (ADR 0014).
    pub fn presented_full_screen_mode(
        &self,
        configuration: &RuntimeConfiguration,
    ) -> FullScreenMode {
        match self.full_screen {
            InstanceFullScreen::Primary => configuration[self.launcher].full_screen_mode,
            InstanceFullScreen::Assistant(mode) => mode,
        }
    }

    /// Flips the assistant's temporary Full Screen Mode. Panics for a primary instance, which
    /// presents in its launcher's mode and carries none.
    pub fn toggle_full_screen_mode(&mut self) {
        let InstanceFullScreen::Assistant(mode) = self.full_screen else {
            panic!("a toggled instance is an assistant carrying a temporary mode");
        };
        self.full_screen = InstanceFullScreen::Assistant(mode.toggled());
    }

    /// Returns the instance's view, or `None` when the instance shows none with this id.
    pub fn view_mut(&mut self, view: ViewId) -> Option<&mut ViewState> {
        self.view.as_mut().filter(|shown| shown.id() == view)
    }
}

/// The Full Screen Mode state of an instance (ADR 0014), combining the two
/// instance kinds with how each one's mode is determined: a `Primary` instance
/// presents in its launcher's persisted mode, an `Assistant` owns a temporary
/// mode of its own. Folding the kinds together keeps a primary instance with its
/// own mode unrepresentable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstanceFullScreen {
    Primary,
    Assistant(FullScreenMode),
}

impl From<InstanceKind> for InstanceFullScreen {
    /// The state an instance of this kind starts in. An assistant starts in the regular mode.
    fn from(kind: InstanceKind) -> Self {
        match kind {
            InstanceKind::Primary => Self::Primary,
            InstanceKind::Assistant => Self::Assistant(FullScreenMode::Regular),
        }
    }
}

/// What an instance was started as (ADR 0014). A `Primary` instance presents in
/// its launcher's persisted Full Screen Mode; an `Assistant` instance carries
/// its own temporary mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InstanceKind {
    #[default]
    Primary,
    Assistant,
}

impl InstanceKind {
    /// Shift starts an assistant (ADR 0014).
    pub fn from_modifiers(modifiers: ModifiersState) -> Self {
        if modifiers.shift_key() {
            Self::Assistant
        } else {
            Self::Primary
        }
    }

    /// The Full Screen Mode a new instance of this kind starts in: an
    /// assistant's temporary mode starts regular; a primary instance presents in
    /// the launcher's mode.
    pub fn initial_full_screen_mode(self, launcher_mode: FullScreenMode) -> FullScreenMode {
        match self {
            Self::Primary => launcher_mode,
            Self::Assistant => FullScreenMode::Regular,
        }
    }
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    /// A visor whose center instance stopped has no center until another instance gets the focus.
    #[test]
    fn a_stopped_instance_is_no_longer_the_center() {
        let launcher = LaunchProfileId::new();
        let mut instances = InstanceStore::default();
        let [first, second] = [0, 1].map(|position| {
            let instance = Uuid::new_v4().into();
            instances.insert(instance, position, started_from(launcher));
            instance
        });
        instances.set_center_visor_instance(first);

        instances.remove(second);
        assert_eq!(instances.center_visor_instance(launcher), Some(first));

        instances.insert(second, 1, started_from(launcher));
        instances.remove(first);
        assert_eq!(instances.center_visor_instance(launcher), None);
        assert_eq!(instances.of_launcher(launcher), [second]);
    }

    fn started_from(launcher: LaunchProfileId) -> InstanceState {
        InstanceState::new(
            launcher,
            InstanceParameters::default(),
            InstanceKind::Primary,
        )
    }
}
