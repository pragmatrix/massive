use std::time::Instant;

use winit::event::MouseButton;
use winit::keyboard::ModifiersState;

use massive_animation::Movement;
use massive_applications::ViewEvent;
use massive_applications::prelude::*;
use massive_geometry::{Color, Size, SizePx};
use massive_input::EventManager;
use massive_layout::Size as LayoutSize;
use massive_motion::{Animated, AnimationProgress};
use massive_scene::prelude::*;
use massive_shapes::{self as shapes, IntoShape, Shape, Size as SizeExt};

use crate::controls::{Control, LayoutItem, Leaf, Resizes};
use crate::policy::colors;
use crate::policy::constants::{launcher, mcp_indicator};

/// The side of a launcher that its slot shows while no instance covers it: a backdrop with the
/// launcher's name.
#[derive(Debug)]
pub struct LauncherFace {
    item: Leaf,
    movement: Movement<LauncherMovement>,
    /// Held only because dropping the handle removes the name from the scene.
    _name: Handle<Visual>,
    /// The face needs an event manager of its own, because the positions in its events are relative
    /// to it.
    event_manager: EventManager<ViewEvent>,
}

impl LauncherFace {
    pub fn new(name: &str, background_color: Color, slot_extent: SizePx) -> Self {
        let item = Leaf::new(LayoutSize::from(slot_extent));
        // The layout run writes the alpha of the item's own location, so the face fades one below.
        // The renderer skips it at alpha 0, which keeps it out of the depth buffer under instances.
        let (_, mut fade_location) = identity_location().relative_to(item.location()).submit();
        let mut background = Visual::new(&fade_location, []).submit();

        let name = name
            // Idea: To not waste so much memory here for large fonts, may use a quality index that
            // is automatically applied based on the font, small fonts high quality, large fonts,
            // lower quality, the quality index starts with 1 and is the effective pixel resolution
            // divisor: Quality 1: original size, quality 2: 1/4th the memory in use (horizontal
            // size / 2, vertical size / 2)
            //
            // Idea: No, this should be fully automatic depending of how large the font is shown I
            // guess. Make this independent of the font size, but dependent on what is visible (a
            // background optimizer).
            .size(launcher::NAME_FONT_SIZE)
            .shape()
            .map(|r| r.with_color(colors::launcher::TEXT).into_shape())
            .at(&fade_location)
            .with_decal_order(0)
            .submit();

        let movement = movement(
            LauncherMovement {
                size: Size::default(),
                fader: 1.0.into(),
                background_color: background_color.into(),
            },
            move |movement, progress| {
                movement.apply_animations(progress, &mut background, &mut fade_location);
            },
        )
        .mount();

        Self {
            item,
            movement,
            _name: name,
            event_manager: EventManager::default(),
        }
    }

    pub fn layout_item_mut(&mut self) -> &mut LayoutItem {
        &mut self.item
    }

    pub fn set_slot_extent(&mut self, slot_extent: SizePx) {
        self.item.set_measured(LayoutSize::from(slot_extent));
    }

    /// Fades to `color`, for example when an MCP root starts or stops covering the launcher
    /// (ADR 0036).
    pub fn set_background_color(&mut self, color: Color) {
        self.movement
            .queue_modification(self.item.animation_mode(), move |movement, context| {
                movement.background_color.animate_with(
                    context,
                    color,
                    mcp_indicator::COLOR_DURATION,
                    mcp_indicator::COLOR_INTERPOLATION,
                );
            });
    }

    pub fn fade_out(&mut self) {
        self.fade_to(0.0);
    }

    pub fn fade_in(&mut self) {
        self.fade_to(1.0);
    }

    fn fade_to(&mut self, alpha: f32) {
        self.movement
            .queue_modification(self.item.animation_mode(), move |movement, context| {
                movement.fader.animate_with(
                    context,
                    alpha,
                    launcher::FADING_DURATION,
                    launcher::FADING_INTERPOLATION,
                );
            });
    }

    /// Feeds `event` to the face, and returns the keyboard modifiers when it completes a click.
    pub fn detect_click(&mut self, event: ViewEvent) -> Option<ModifiersState> {
        let event = self.event_manager.add_event(event, Instant::now())?;
        event.detect_click(MouseButton::Left)?;
        Some(event.keyboard_modifiers())
    }
}

impl Control for LauncherFace {
    fn layout_item(&self) -> &LayoutItem {
        &self.item
    }

    fn apply_layout(&mut self, resizes: &mut Resizes) {
        if let Some(resize) = resizes.take(&self.item) {
            // The face is one slot extent and changes only when all views are resized, so its size
            // is set, not animated.
            resize.apply(|size| {
                self.movement
                    .modify(move |movement, _| movement.size = size.xy());
            });
        }
    }
}

#[derive(Debug)]
struct LauncherMovement {
    size: Size,
    /// The alpha of the background and the name.
    fader: Animated<f32>,
    /// Lives in the movement, because the movement redraws the background on every step.
    background_color: Animated<Color>,
}

impl LauncherMovement {
    fn apply_animations(
        &mut self,
        progress: AnimationProgress,
        background: &mut Handle<Visual>,
        fade_location: &mut Handle<Location>,
    ) {
        fade_location.set_alpha(*self.fader.proceed_with(progress));
        let background_color = *self.background_color.proceed_with(progress);

        // Performance: How can we not call this if neither the rectangle nor the color changes.
        background.set_shapes([background_shape(self.size, background_color)].into());
    }
}

fn background_shape(size: Size, color: Color) -> Shape {
    shapes::Rect::new(size.to_rect(), color).into()
}
