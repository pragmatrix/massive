use std::sync::Arc;

use tokio::sync::mpsc::UnboundedSender;

use massive_animation::Movement;
use massive_applications::prelude::*;
use massive_applications::{InstanceId, InstanceMessage, ViewEvent, ViewId};
use massive_geometry::{Rect, Size, SizePx, Transform};
use massive_layout::Size as LayoutSize;
use massive_motion::Animated;
use massive_scene::LocationSpace;
use massive_scene::prelude::*;
use massive_shapes::{self as shapes, Shape};

use crate::controls::{Control, LayoutItem, Leaf, Resizes};
use crate::desktop_system::{FocusableTarget, KeyContext, KeyHandler, KeyInput, KeyOutcome};
use crate::policy::colors;
use crate::policy::constants::structural_animation;

/// Shows the view of an application and tells the application its size.
///
/// It keeps the space free while the application shows no view.
#[derive(Debug)]
pub struct HostedView {
    instance: InstanceId,
    item: Leaf,
    root: InstanceRoot,
    background: InstanceBackground,
    /// Fades the view and its background.
    view_alpha: Movement<Animated<f32>>,
    /// `None` while the application shows no view.
    application_view: Option<ApplicationView>,
}

impl HostedView {
    pub fn new(instance: InstanceId, view_size: SizePx, mut root: InstanceRoot) -> Self {
        let mut item = Leaf::new(LayoutSize::from(view_size));
        item.set_hit_target(FocusableTarget::Instance(instance));
        let (_, mut fade_location) = identity_location().relative_to(item.location()).submit();
        fade_location.set_alpha(0.0);
        root.attach_to(&fade_location);
        let background = InstanceBackground::new(&root.background_location);
        let view_alpha = movement(Animated::new(0.0), move |view_alpha, progress| {
            fade_location.set_alpha(*view_alpha.proceed_with(progress));
        })
        .mount();

        Self {
            instance,
            item,
            root,
            background,
            view_alpha,
            application_view: None,
        }
    }

    pub fn layout_item_mut(&mut self) -> &mut LayoutItem {
        &mut self.item
    }

    /// Returns the size the view gets.
    pub fn view_size(&self) -> SizePx {
        let measured = self.item.measured().expect("a leaf states its size").size;
        SizePx::new(measured[0], measured[1])
    }

    /// Sets the size the view gets.
    pub fn set_view_size(&mut self, view_size: SizePx) {
        self.item.set_measured(LayoutSize::from(view_size));
    }

    /// Fades in the view the application created.
    pub fn show(&mut self, mut application_view: ApplicationView) {
        // The view may have another size than the space kept free for it, and that space does not
        // get a new size in the next layout.
        application_view.resize(self.view_size());
        self.item
            .set_hit_target(FocusableTarget::View(self.instance, application_view.id));
        self.application_view = Some(application_view);
        self.view_alpha.modify(|view_alpha, context| {
            view_alpha.snap(0.0);
            view_alpha.animate_with(
                context,
                1.0,
                structural_animation::DURATION,
                structural_animation::INTERPOLATION,
            );
        });
    }

    /// Hides the view the application destroyed.
    pub fn hide(&mut self) {
        self.application_view = None;
        self.item
            .set_hit_target(FocusableTarget::Instance(self.instance));
        self.view_alpha.modify(|view_alpha, _| view_alpha.snap(0.0));
    }

    fn set_size(&mut self, size: Size) {
        self.root
            .view_transform
            .update_if_changed(Transform::from_translation(size.center().with_z(0.0)));
        self.background.set_size(size);
        if let Some(application_view) = &mut self.application_view {
            application_view.resize(SizePx::new(size.width as u32, size.height as u32));
        }
    }
}

impl Control for HostedView {
    fn layout_item(&self) -> &LayoutItem {
        &self.item
    }

    fn apply_layout(&mut self, resizes: &mut Resizes) {
        if let Some(resize) = resizes.take(&self.item) {
            resize.apply(|size| self.set_size(size.xy()));
        }
    }
}

/// The last level of the focus path: the application receives every key that reaches it.
impl KeyHandler for HostedView {
    fn handle_key(&self, input: &KeyInput, _context: &KeyContext<'_>) -> KeyOutcome {
        KeyOutcome::Forward(input.view_event().clone())
    }
}

impl Drop for HostedView {
    /// Takes the application's view out of the desktop. The application still owns it, and it would
    /// keep the locations above it alive.
    fn drop(&mut self) {
        self.root.detach();
    }
}

/// The view of an application, as the desktop reaches it.
#[derive(Debug)]
pub struct ApplicationView {
    id: ViewId,
    instance: UnboundedSender<InstanceMessage>,
    /// The size last sent to the application.
    size: SizePx,
}

impl ApplicationView {
    /// `size` is the size the application created the view with.
    pub fn new(id: ViewId, instance: UnboundedSender<InstanceMessage>, size: SizePx) -> Self {
        Self { id, instance, size }
    }

    fn resize(&mut self, size: SizePx) {
        if self.size == size {
            return;
        }
        self.size = size;
        // An instance that has ended has no view to resize.
        let _ = self
            .instance
            .send(InstanceMessage::View(self.id, ViewEvent::Resized(size)));
    }
}

/// The desktop's scene locations that an application's view hangs below.
///
/// It exists before the instance's control, because an instance is spawned with its view location.
/// Nothing below it is visible until a control takes it.
#[derive(Debug)]
pub struct InstanceRoot {
    view_parent_location: Handle<Location>,
    /// Places the view and its background, both centered. The view location itself belongs to the
    /// instance, which places its views relative to it.
    view_transform: Handle<Transform>,
    /// Where the desktop draws behind the view. It does not refer to the location the instance owns
    /// (ADR 0040).
    background_location: Handle<Location>,
}

impl InstanceRoot {
    /// Creates a root, and the view location to hand over to the instance with its spawn.
    ///
    /// The instance owns the view location from then on (ADR 0040).
    pub fn new() -> (Self, Handle<Location>) {
        let (_, mut view_parent_location) = identity_location().submit();
        view_parent_location.set_alpha(0.0);
        let (view_transform, view_location) = identity_location()
            .relative_to(&view_parent_location)
            .submit();
        let background_location = view_transform
            .to_location()
            .relative_to(&view_parent_location)
            .submit();
        let root = Self {
            view_parent_location,
            view_transform,
            background_location,
        };
        (root, view_location)
    }

    fn attach_to(&mut self, parent: &Handle<Location>) {
        self.view_parent_location.set_parent(parent);
        self.view_parent_location.set_alpha(1.0);
    }

    fn detach(&mut self) {
        self.view_parent_location.set_alpha(0.0);
        self.view_parent_location.set_parent(LocationSpace::World);
    }
}

/// What the desktop draws behind a view.
#[derive(Debug)]
struct InstanceBackground {
    visual: Handle<Visual>,
}

impl InstanceBackground {
    fn new(location: &Handle<Location>) -> Self {
        Self {
            visual: Visual::new(location, []).submit(),
        }
    }

    fn set_size(&mut self, size: Size) {
        let rect = size.to_rect();
        self.visual
            .set_shapes(background_shapes(rect - rect.center()));
    }
}

fn background_shapes(rect: Rect) -> Arc<[Shape]> {
    [shapes::Rect::new(rect, colors::instance::BACKGROUND).into()].into()
}
