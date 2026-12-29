use std::sync::Arc;

use tokio::sync::mpsc::UnboundedSender;

use massive_applications::{InstanceMessage, ViewEvent, ViewId};
use massive_controls::AnimatedBox;
use massive_controls::prelude::*;
use massive_geometry::{Color, Quaternion};
use massive_scene::LocationSpace;

/// Shows the view of an application and tells the application its size.
///
/// It keeps the space free while the application shows no view.
#[derive(Debug)]
pub struct HostedView {
    item: Leaf,
    view_parent_location: Handle<Location>,
    movement: Movement<HostedViewMovement>,
    /// `None` while the application shows no view.
    application_view: Option<ApplicationView>,
}

/// How a hosted view looks where the application draws nothing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HostedViewStyle {
    pub background_color: Color,
}

impl HostedView {
    pub fn new(view_size: SizePx, root: InstanceRoot, style: HostedViewStyle) -> Self {
        let item = Leaf::new(LayoutSize::from(view_size));
        let mut animated_box = AnimatedBox::new(&item);
        animated_box.hide();
        let InstanceRoot {
            mut view_parent_location,
            view_transform,
            background_location,
        } = root;
        view_parent_location.set_parent(animated_box.location());
        view_parent_location.set_alpha(1.0);
        let initial = HostedViewMovement {
            animated_box,
            extent: Size::default(),
            view_transform,
            background_color: style.background_color,
            background: Visual::new(&background_location, []).submit(),
        };
        let movement = movement(initial, HostedViewMovement::apply).mount();

        Self {
            item,
            view_parent_location,
            movement,
            application_view: None,
        }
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
        self.application_view = Some(application_view);
        self.movement
            .modify(|movement, context| movement.animated_box.fade_in(context));
    }

    /// Hides the view the application destroyed.
    pub fn hide(&mut self) {
        self.application_view = None;
        self.movement
            .modify(|movement, _| movement.animated_box.hide());
    }

    fn set_size(&mut self, size: Size) {
        self.movement
            .modify(move |movement, context| movement.animated_box.resize(context, size));
        if let Some(application_view) = &mut self.application_view {
            application_view.resize(SizePx::new(size.width as u32, size.height as u32));
        }
    }
}

impl ControlPart for HostedView {
    fn layout_item(&self) -> LayoutItemRef {
        self.item.to_ref()
    }

    fn layout_item_mut(&mut self) -> &mut LayoutItem {
        &mut self.item
    }

    fn apply_layout(&mut self, resizes: &mut Resizes) {
        if let Some(resize) = resizes.take(&self.item) {
            resize.apply(|size| self.set_size(size.xy()));
        }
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

    pub fn id(&self) -> ViewId {
        self.id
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

#[derive(Debug)]
struct HostedViewMovement {
    /// Holds the view and its background.
    animated_box: AnimatedBox,
    /// The extent the application draws the view at, which is scaled to the shown size. It is empty
    /// until a view is shown.
    extent: Size,
    view_transform: Handle<Transform>,
    background_color: Color,
    background: Handle<Visual>,
}

impl HostedViewMovement {
    fn apply(&mut self, progress: AnimationProgress) {
        let size = self.animated_box.advance(progress);
        if size.is_empty() || self.extent.is_empty() {
            return;
        }
        let scale = (size.width / self.extent.width).min(size.height / self.extent.height);
        let transform = Transform::new(size.center().with_z(0.0), Quaternion::IDENTITY, scale);
        // The background depends on the same size and scale. While only the alpha fades, building it
        // again would allocate in every frame.
        if *self.view_transform.value() == transform {
            return;
        }
        self.view_transform.update(transform);
        // The background is drawn at the view's scale, but it covers the whole size.
        self.background
            .set_shapes(background_shapes(size / scale, self.background_color));
    }
}

/// Returns a rectangle of `size` and `color` around the origin.
fn background_shapes(size: Size, color: Color) -> Arc<[Shape]> {
    let rect = size.to_rect();
    let rect = rect - rect.center();
    [shapes::Rect::new(rect, color).into()].into()
}
