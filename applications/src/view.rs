use anyhow::Result;
use derive_more::{From, Into};
use uuid::Uuid;
use winit::window::CursorIcon;

use massive_geometry::{BoxPx, Rect, Size, SizePx};
use massive_scene::Id;
use massive_scene::prelude::*;

use crate::prelude::*;
use crate::{InstanceChange, ViewId};

/// A view of one instance, whose desktop-side presenter state is driven by the typed
/// `InstanceChange`s it pushes into the task's change queue (ADR 0008).
#[derive(Debug)]
pub struct View {
    id: ViewId,
    transform: Handle<Transform>,
    location: Handle<Location>,
    title: String,
    cursor: CursorIcon,
    ime_area: Option<Rect>,
}

impl Drop for View {
    fn drop(&mut self) {
        submit(InstanceChange::DestroyView(self.id));
    }
}

impl View {
    pub(crate) fn new(parent: Id<Location>, extents: BoxPx, role: ViewRole) -> Result<Self> {
        let id = ViewId(Uuid::new_v4());

        let size: Size = SizePx::from(extents.size().cast()).into();
        let local_transform = Transform::from(-size.center()).submit();
        let location = local_transform.to_location().relative_to(parent).submit();

        submit(InstanceChange::CreateView(ViewCreationInfo {
            id,
            role,
            extents,
        }));

        Ok(Self {
            id,
            transform: local_transform,
            location,
            title: String::new(),
            cursor: CursorIcon::default(),
            ime_area: None,
        })
    }

    /// The id of the location that positions the view in the parent desktop space. The view keeps
    /// the location alive.
    pub fn location(&self) -> Id<Location> {
        self.location.id()
    }

    /// Takes over the extent the desktop assigned with
    /// [`ViewEvent::Resized`](crate::ViewEvent::Resized).
    ///
    /// Call it in the submission that draws the view at the new extent. The desktop scales what was
    /// drawn before until then.
    pub fn set_extent(&mut self, size: SizePx) {
        submit(InstanceChange::View(self.id, ViewChange::SetExtent(size)));
        let size: Size = size.into();
        self.transform
            .update_if_changed(Transform::from(-size.center()));
    }

    pub fn set_title(&mut self, title: impl Into<String>) {
        let title = title.into();
        if self.title == title {
            return;
        }

        self.title = title.clone();
        submit(InstanceChange::View(self.id, ViewChange::SetTitle(title)));
    }

    pub fn set_cursor(&mut self, cursor: CursorIcon) {
        if self.cursor == cursor {
            return;
        }

        self.cursor = cursor;
        submit(InstanceChange::View(self.id, ViewChange::SetCursor(cursor)));
    }

    /// Declares the view-local area where text is entered; `Some` enables the IME while the view
    /// is focused and places its candidate window next to the area.
    pub fn set_ime_area(&mut self, area: Option<Rect>) {
        if self.ime_area == area {
            return;
        }

        self.ime_area = area;
        submit(InstanceChange::View(self.id, ViewChange::SetImeArea(area)));
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
/// Some ideas for roles.
pub enum ViewRole {
    #[default]
    Primary,
    Assistant,
    Notification {
        persistent: bool,
    },
}

#[derive(Debug, Clone)]
pub struct ViewCreationInfo {
    pub id: ViewId,
    pub role: ViewRole,
    pub extents: BoxPx,
}

impl ViewCreationInfo {
    pub fn size(&self) -> SizePx {
        self.extents.size().cast()
    }
}

#[derive(Debug)]
pub enum ViewChange {
    /// The view is drawn at this extent from this submission on.
    ///
    /// Feature: This should probably specify a depth too.
    SetExtent(SizePx),
    /// Set the title of the view. The desktop decides how to display it.
    SetTitle(String),
    /// Set the cursor icon for the view.
    SetCursor(CursorIcon),
    /// Set the view-local text input area, `None` disables the IME.
    SetImeArea(Option<Rect>),
}

#[derive(Debug, From, Into)]
pub struct ViewExtent(BoxPx);

impl From<SizePx> for ViewExtent {
    fn from(value: SizePx) -> Self {
        Self(BoxPx::from_size(value.to_i32()))
    }
}

impl From<(u32, u32)> for ViewExtent {
    fn from(value: (u32, u32)) -> Self {
        let sz: SizePx = value.into();
        sz.into()
    }
}
