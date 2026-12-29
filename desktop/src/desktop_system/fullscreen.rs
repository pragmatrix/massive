//! Full Screen Mode (ADR 0014): an instance presentation state that scales the
//! instance's content toward the window instead of its regular panel scale.
//!
//! The mode exists per launcher — one value shared by all of its primary instances,
//! persisted with the desktop configuration — and per assistant instance, where
//! it is temporary. The instance is laid out at the window's size, and the visor
//! scales it down to its slot, so the camera resolves a focused full-screen
//! instance as pixel-perfect at that scale automatically. Focus, navigation,
//! zoom, and resize never change the mode; the only mutator is the
//! `ToggleFullScreenMode` command.

use massive_applications::InstanceId;
use massive_geometry::SizePx;

use super::{Aggregates, DesktopSystem};
use crate::controls::InstanceParts;
use crate::projects::{FullScreenMode, LaunchProfileId};

impl DesktopSystem {
    /// Flips `instance`'s temporary Full Screen Mode. Only assistant instances
    /// carry one; a primary instance always follows its launcher.
    pub fn toggle_assistant_full_screen_mode(&mut self, instance: InstanceId) {
        self.aggregates
            .instances
            .get_mut(instance)
            .expect("a toggled assistant instance runs")
            .toggle_full_screen_mode();
        self.update_view_size(instance);
    }

    /// Flips the Full Screen Mode that the primary instances of `launcher` share.
    pub fn toggle_launcher_full_screen_mode(&mut self, launcher: LaunchProfileId) {
        let mode = &mut self
            .aggregates
            .configuration
            .launcher_mut(launcher)
            .expect("the launcher of a focused target is in the configuration")
            .full_screen_mode;
        *mode = mode.toggled();
        let instances = self.aggregates.instances.of_launcher(launcher).to_vec();
        for instance in instances {
            self.update_view_size(instance);
        }
    }

    /// Gives every view the size its instance presents at.
    pub fn update_all_view_sizes(&mut self) {
        let Aggregates {
            configuration,
            instances,
            instance_title_bar_metrics,
            ..
        } = &self.aggregates;
        for (instance, state) in instances.iter() {
            let view_size = view_size(
                state.presented_full_screen_mode(configuration),
                self.default_view_size,
                self.window_state.inner_size,
                instance_title_bar_metrics.height,
            );
            let control = self
                .control
                .instance_mut(instance, configuration, instances)
                .expect("a running instance has a control");
            InstanceParts::view_mut(control)
                .content
                .set_view_size(view_size);
        }
    }
}

/// The size a view presents at in `mode` (ADR 0014, ADR 0019): the default size, or the window
/// below the instance title bar. The title bar spans the same width.
///
/// The view is at least one pixel high, also in a window no higher than the title bar.
pub fn view_size(
    mode: FullScreenMode,
    default_view_size: SizePx,
    window_size: SizePx,
    title_bar_height: u32,
) -> SizePx {
    match mode {
        FullScreenMode::Regular => default_view_size,
        FullScreenMode::FullScreen => SizePx::new(
            window_size.width,
            // A size without height cannot animate.
            window_size.height.saturating_sub(title_bar_height).max(1),
        ),
    }
}
