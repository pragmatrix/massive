use std::sync::Arc;

use tokio::sync::mpsc::UnboundedSender;

use massive_applications::{InstanceId, InstanceMessage, ViewEvent, ViewId};
use massive_geometry::Quaternion;
use massive_motion::RatioSize;
use massive_scene::LocationSpace;

use crate::controls::prelude::*;
use crate::desktop_system::{DesktopTarget, KeyContext, KeyHandler, KeyInput, KeyOutcome};
use crate::policy::colors;
use crate::policy::constants::structural_animation;

/// Shows the view of an application and tells the application its size.
///
/// It keeps the space free while the application shows no view.
#[derive(Debug)]
pub struct HostedView {
    instance: InstanceId,
    item: Leaf,
    view_parent_location: Handle<Location>,
    movement: Movement<HostedViewMovement>,
    /// `None` while the application shows no view.
    application_view: Option<ApplicationView>,
}

impl HostedView {
    pub fn new(instance: InstanceId, view_size: SizePx, root: InstanceRoot) -> Self {
        let mut item = Leaf::new(LayoutSize::from(view_size));
        item.set_hit_target(DesktopTarget::Instance(instance));
        let (_, mut fade_location) = identity_location().relative_to(item.location()).submit();
        fade_location.set_alpha(0.0);
        let InstanceRoot {
            mut view_parent_location,
            mut view_transform,
            background_location,
        } = root;
        view_parent_location.set_parent(&fade_location);
        view_parent_location.set_alpha(1.0);
        let mut background = Visual::new(&background_location, []).submit();
        let movement = movement(HostedViewMovement::default(), move |movement, progress| {
            movement.apply(
                progress,
                &mut fade_location,
                &mut view_transform,
                &mut background,
            );
        })
        .mount();

        Self {
            instance,
            item,
            view_parent_location,
            movement,
            application_view: None,
        }
    }

    pub fn layout_item_mut(&mut self) -> &mut LayoutItem {
        &mut self.item
    }

    /// Returns the id of the application's view, or `None` while none is shown.
    pub fn application_view_id(&self) -> Option<ViewId> {
        self.application_view.as_ref().map(|view| view.id)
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

    /// Sets the extent the application draws the view at.
    ///
    /// The application takes over a new size only some frames after it was told.
    pub fn set_extent(&mut self, extent: SizePx) {
        self.movement
            .modify(move |movement, _| movement.extent = extent.into());
    }

    /// Fades in the view the application created.
    pub fn show(&mut self, mut application_view: ApplicationView) {
        self.set_extent(application_view.size);
        // The view may have another size than the space kept free for it, and that space does not
        // get a new size in the next layout.
        application_view.resize(self.view_size());
        self.item
            .set_hit_target(DesktopTarget::View(self.instance, application_view.id));
        self.application_view = Some(application_view);
        self.movement.modify(|movement, context| {
            movement.alpha.snap(0.0);
            movement.alpha.animate_with(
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
            .set_hit_target(DesktopTarget::Instance(self.instance));
        self.movement.modify(|movement, _| movement.alpha.snap(0.0));
    }

    fn set_size(&mut self, size: Size) {
        self.movement.modify(move |movement, context| {
            movement.size.animate_with(
                context,
                RatioSize(size),
                structural_animation::DURATION,
                structural_animation::INTERPOLATION,
            );
        });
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
        self.view_parent_location.set_alpha(0.0);
        self.view_parent_location.set_parent(LocationSpace::World);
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
}

#[derive(Debug, Default)]
struct HostedViewMovement {
    /// Fades the view and its background.
    alpha: Animated<f32>,
    /// The size the view is shown at.
    ///
    /// It interpolates by ratio, because Full Screen Mode changes it together with the scale of the
    /// instance, which interpolates by ratio too (ADR 0048).
    size: Animated<RatioSize>,
    /// The extent the application draws the view at, which is scaled to the shown size. It is empty
    /// until a view is shown.
    extent: Size,
}

impl HostedViewMovement {
    fn apply(
        &mut self,
        progress: AnimationProgress,
        fade_location: &mut Handle<Location>,
        view_transform: &mut Handle<Transform>,
        background: &mut Handle<Visual>,
    ) {
        fade_location.set_alpha(*self.alpha.proceed_with(progress));
        let RatioSize(size) = *self.size.proceed_with(progress);
        if size.is_empty() || self.extent.is_empty() {
            return;
        }
        let scale = (size.width / self.extent.width).min(size.height / self.extent.height);
        let transform = Transform::new(size.center().with_z(0.0), Quaternion::IDENTITY, scale);
        // The background depends on the same size and scale. While only the alpha fades, building it
        // again would allocate in every frame.
        if *view_transform.value() == transform {
            return;
        }
        view_transform.update(transform);
        // The background is drawn at the view's scale, but it covers the whole size.
        background.set_shapes(background_shapes(size / scale));
    }
}

/// Returns a rectangle of `size` around the origin.
fn background_shapes(size: Size) -> Arc<[Shape]> {
    let rect = size.to_rect();
    let rect = rect - rect.center();
    [shapes::Rect::new(rect, colors::instance::BACKGROUND).into()].into()
}
