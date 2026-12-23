mod matrix;

use std::collections::HashMap;
use std::mem;
#[cfg(test)]
use std::sync::Arc;

use indexmap::IndexMap;

use massive_controls::prelude::*;
use massive_controls::{TitleBar, TitleBarHeight, TitleBarStyle};
use massive_geometry::TransformedBox;
use massive_layout::VStack;

use matrix::Matrix;

use super::SlotControl;
use crate::desktop_system::change::Zoom;
use crate::desktop_system::{
    DesktopCommand, DesktopTarget, KeyContext, KeyFocus, KeyHandler, KeyInput, KeyOutcome,
    McpActivation, SelectionOperation, Shortcut,
};
use crate::policy::colors;
use crate::policy::constants::{mcp_indicator, project, structural_animation};
use crate::projects::{MatrixRect, ProjectId, SlotContent, SlotPosition};

/// Shows a project: its header above the matrix with its slots (ADR 0011).
#[derive(Debug)]
pub struct ProjectControl {
    id: ProjectId,
    /// The header above the matrix.
    item: Arrangement<VStack>,
    header: TitleBar,
    matrix: Arrangement<Matrix>,
    /// In no particular order, because the matrix knows the position of each slot.
    slots: IndexMap<SlotContent, SlotControl>,
}

impl ProjectControl {
    pub fn new(
        id: ProjectId,
        header_text: &str,
        mcp_activation: McpActivation,
        column_count: u32,
        slot_extent: SizePx,
    ) -> Self {
        let style = TitleBarStyle {
            background_color: mcp_activation.project_header_background(),
            text_color: colors::title_bar::TEXT,
            font_size: project::HEADER_FONT_SIZE,
            indent: 0.0,
            height: TitleBarHeight::AtLeast(project::HEADER_MIN_HEIGHT),
            motion_profile: structural_animation::PROFILE,
            color_motion_profile: mcp_indicator::COLOR_PROFILE,
        };
        let mut header = TitleBar::new(style, header_text);
        let mut matrix = Arrangement::new(Matrix::new(column_count, slot_extent));

        let padding = [project::PADDING, project::PADDING, 0];
        let mut item = Arrangement::new(VStack {
            spacing: project::HEADER_SPACING,
            padding: (padding, padding).into(),
        });
        item.set_hit_target(DesktopTarget::Project(id));
        item.insert_at(0.into(), header.layout_item_mut(), ());
        item.insert_at(1.into(), &mut matrix, ());

        Self {
            id,
            item,
            header,
            matrix,
            slots: IndexMap::new(),
        }
    }

    pub fn id(&self) -> ProjectId {
        self.id
    }

    pub fn layout_item_mut(&mut self) -> &mut LayoutItem {
        &mut self.item
    }

    /// Returns the layout item of the header.
    #[cfg(test)]
    pub fn header_item(&self) -> &LayoutItem {
        self.header.layout_item()
    }

    /// See [`TitleBar::text_shapes`].
    #[cfg(test)]
    pub fn header_text_shapes(&self) -> Arc<[Shape]> {
        self.header.text_shapes()
    }

    pub fn slot(&self, content: SlotContent) -> Option<&SlotControl> {
        self.slots.get(&content)
    }

    pub fn slot_mut(&mut self, content: SlotContent) -> Option<&mut SlotControl> {
        self.slots.get_mut(&content)
    }

    pub fn slots(&self) -> impl Iterator<Item = &SlotControl> {
        self.slots.values()
    }

    pub fn slots_mut(&mut self) -> impl Iterator<Item = &mut SlotControl> {
        self.slots.values_mut()
    }

    /// Returns where each slot is shown.
    ///
    /// Panics before the layout run that measures a new slot.
    pub fn slot_positions(&self) -> HashMap<SlotContent, SlotPosition> {
        self.matrix
            .read(|matrix, _| matrix.slot_positions().collect())
            .expect("a layout run has measured every slot")
    }

    /// Shows `slot` at `position`.
    ///
    /// A control that was shown in another project animates to its new place.
    pub fn insert_slot(&mut self, position: SlotPosition, mut slot: SlotControl) {
        let content = slot.content();
        let end = self.matrix.child_count().into();
        self.matrix
            .insert_at(end, slot.layout_item_mut(), (position, content));
        let replaced = self.slots.insert(content, slot);
        assert!(replaced.is_none(), "slot content is added once");
    }

    /// Takes the control of `content` out of the project, to drop it or to insert it elsewhere.
    pub fn take_slot(&mut self, content: SlotContent) -> SlotControl {
        self.slots
            .swap_remove(&content)
            .expect("the content sits in a slot of this project")
    }

    /// Fades the header out on the slot with `content`, and returns the controls of all slots, to
    /// insert them elsewhere.
    ///
    /// The header moves along with that slot, so it stays above the slots while they move.
    /// `nesting_depth` is the number of projects above this one. A header covers those of projects
    /// with a lower one while they fade out, too (see [`TitleBar::fade_out_on`]).
    pub fn fade_out_header_on(
        self,
        content: SlotContent,
        nesting_depth: usize,
    ) -> impl Iterator<Item = SlotControl> {
        self.header
            .fade_out_on(self.slots[&content].layout_item(), nesting_depth);
        self.slots.into_values()
    }

    /// Moves the slot with `content` to `position`.
    pub fn set_slot_position(&mut self, content: SlotContent, position: SlotPosition) {
        let slot = &self.slots[&content];
        self.matrix
            .set_child_input(slot.layout_item(), (position, content));
    }

    /// Sets the number of columns the matrix lays out (ADR 0035).
    pub fn set_column_count(&mut self, column_count: u32) {
        self.matrix
            .update(|matrix| matrix.set_column_count(column_count));
    }

    /// Sets the size of a slot, here and in all projects below.
    pub fn set_slot_extent(&mut self, slot_extent: SizePx) {
        self.matrix
            .update(|matrix| matrix.set_slot_extent(slot_extent));
        for slot in self.slots.values_mut() {
            slot.set_slot_extent(slot_extent);
        }
    }

    /// Shows a changed header text or MCP activation (ADR 0036).
    pub fn set_header(&mut self, text: &str, mcp_activation: McpActivation) {
        self.header.set_text(text);
        self.header
            .set_background_color(mcp_activation.project_header_background());
    }

    /// Lets a new group appear around its slots, while the slot with `content` moves into it
    /// (ADR 0026).
    pub fn animate_in_with(&mut self, content: SlotContent) {
        let leader = self.slots[&content].layout_item().to_ref();
        self.item.follow(leader);
        self.header.fade_in();
    }

    /// Keeps the project and its header with `slot`, a slot anywhere below it, while a grouping or
    /// ungrouping moves the header to another place above `slot` (ADR 0052).
    ///
    /// Call it before `slot` is taken out of its project. Nothing else may be in the project,
    /// because it would be dragged along.
    pub fn move_header_on(&mut self, slot: LayoutItemRef) {
        self.header.move_on(slot);
        self.item.follow(slot);
    }

    /// Shows the header in place of the header of `ungrouped`, a nested project that gets
    /// ungrouped, while the header at the old place moves there and fades out (ADR 0052).
    ///
    /// `ungrouped` must be the only content. `first_content` is in one of its slots, and all of
    /// them must move into this project before the next layout run. See [`Self::fade_out_header_on`]
    /// for `nesting_depth`.
    pub fn take_over_header(
        &mut self,
        ungrouped: &ProjectControl,
        first_content: SlotContent,
        nesting_depth: usize,
    ) {
        let first_slot = ungrouped.slots[&first_content].layout_item();
        let header = TitleBar::new(self.header.style(), self.header.text());
        mem::replace(&mut self.header, header).fade_out_toward(
            &ungrouped.header,
            first_slot,
            nesting_depth,
        );
        self.item
            .insert_at(0.into(), self.header.layout_item_mut(), ());
        // When projects are ungrouped in quick succession, the old place is far outside the window.
        // A header that is not fading would sweep through the window from there, enlarged.
        self.item.follow(first_slot.to_ref());
    }

    /// Returns the box that the columns and rows of `rect` cover, or `None` when `rect` reaches
    /// beyond them. A selection's outline goes there (ADR 0025).
    pub fn matrix_area_box(&self, rect: MatrixRect) -> Option<TransformedBox> {
        let matrix_box = self.matrix.to_ref().target_box()?.bounds;
        let measured_size = self.matrix.measured()?.size;
        self.matrix
            .read(|matrix, children| matrix.area_box(children, measured_size, matrix_box, rect))?
    }
}

impl Control for ProjectControl {
    fn layout_item(&self) -> &LayoutItem {
        &self.item
    }

    fn apply_layout(&mut self, resizes: &mut Resizes) {
        if !resizes.affects(&self.item) {
            return;
        }
        self.header.apply_layout(resizes);
        if resizes.affects(&self.matrix) {
            for slot in self.slots.values_mut() {
                slot.apply_layout(resizes);
            }
        }
    }
}

/// A project receives no text input, so Enter, with or without Cmd, enters it while it is the
/// keyboard focus (ADR 0018). Cmd+A selects all slots of the project whose matrix holds the focused
/// slot, unless an instance has the focus, whose application keeps Cmd+A (ADR 0030).
impl KeyHandler for ProjectControl {
    fn handle_key(&self, input: &KeyInput, context: &KeyContext<'_>) -> KeyOutcome {
        let selects_all =
            context.focused_slot_project == Some(self.id) && context.focus != KeyFocus::Instance;
        let command = match Shortcut::from_input(input) {
            Some(Shortcut::SelectAll) if selects_all => DesktopCommand::SelectAll(self.id),
            _ if !context.is_focused => return KeyOutcome::Pass,
            Some(Shortcut::Enter | Shortcut::CommandEnter) => DesktopCommand::Zoom(Zoom::Enter),
            Some(Shortcut::RemoveSlot) => {
                DesktopCommand::ConfigureSelection(SelectionOperation::Remove)
            }
            _ => return KeyOutcome::Pass,
        };
        KeyOutcome::Consumed(command.into())
    }
}
