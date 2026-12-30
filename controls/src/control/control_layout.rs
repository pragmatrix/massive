use std::fmt;

use massive_layout::ArrangementLayouter;

use super::{
    AnyChildLayouter, ChildLayoutInput, Control, ControlChildren, ControlLayoutInput, PartAccess,
    PlacedPart,
};
use crate::arrangement_tree::{Anchor, Anchoring, Arrangement, LayoutItem};
use crate::control_behavior::{ControlBehavior, ControlDomain};
use crate::control_part::ControlPart;
use crate::layouter::ChildLayouter;

/// How the parts and the children of a control are arranged.
///
/// It is stated apart from the parts, so the same parts can be arranged differently. The layouter
/// `L` arranges the members in the order in which they were added.
pub struct ControlLayout<C: ControlBehavior<D>, D: ControlDomain, L: ArrangementLayouter> {
    layouter: L,
    members: Vec<(LayoutMember<C, D>, L::ChildInput)>,
    anchored_parts: Vec<AnchoredPart<C>>,
}

/// One member of a control's layout: a part, or all children together.
///
/// Without it, a layout could not place the children between two parts.
enum LayoutMember<C: ControlBehavior<D>, D: ControlDomain> {
    Part(PartAccess<C>),
    Children(Box<AnyChildLayouter<C, D>>),
}

/// A part that the layout puts at an anchor instead of into the outer arrangement.
struct AnchoredPart<C> {
    part: PartAccess<C>,
    anchor: Anchor,
    anchoring: Anchoring,
}

impl<C: ControlBehavior<D>, D: ControlDomain, L: ArrangementLayouter> ControlLayout<C, D, L> {
    /// Creates a layout without members, which `layouter` will arrange.
    pub fn new(layouter: L) -> Self {
        Self {
            layouter,
            members: Vec::new(),
            anchored_parts: Vec::new(),
        }
    }

    /// Adds the part that `part` returns, with what the layouter needs to know about it.
    pub fn part_with(
        mut self,
        input: L::ChildInput,
        part: fn(&mut C) -> &mut dyn ControlPart,
    ) -> Self {
        self.members.push((LayoutMember::Part(part), input));
        self
    }

    /// Adds all children as one member, with what the layouter needs to know about it.
    ///
    /// `child_layouter` arranges the children among themselves.
    pub fn children_with<M>(mut self, input: L::ChildInput, child_layouter: M) -> Self
    where
        M: ChildLayouter<
                ControlLayoutInput = ControlLayoutInput<C, D>,
                ChildLayoutInput = ChildLayoutInput<C, D>,
            >,
    {
        let children = LayoutMember::Children(Box::new(child_layouter));
        self.members.push((children, input));
        self
    }

    /// Adds a part that is anchored and takes no space, such as a badge in a corner.
    ///
    /// The anchor is a coordinate space or the layout item of another part. The control becomes the
    /// owner of the part (ADR 0052).
    pub fn anchored(
        mut self,
        part: fn(&mut C) -> &mut dyn ControlPart,
        anchor: impl Into<Anchor>,
        anchoring: Anchoring,
    ) -> Self {
        self.anchored_parts.push(AnchoredPart {
            part,
            anchor: anchor.into(),
            anchoring,
        });
        self
    }
}

/// The members of a layouter that needs to know nothing about each of them, such as a stack.
impl<C: ControlBehavior<D>, D: ControlDomain, L: ArrangementLayouter<ChildInput = ()>>
    ControlLayout<C, D, L>
{
    /// Adds the part that `part` returns.
    pub fn part(self, part: fn(&mut C) -> &mut dyn ControlPart) -> Self {
        self.part_with((), part)
    }

    /// Adds all children as one member. `child_layouter` arranges them among themselves.
    pub fn children<M>(self, child_layouter: M) -> Self
    where
        M: ChildLayouter<
                ControlLayoutInput = ControlLayoutInput<C, D>,
                ChildLayoutInput = ChildLayoutInput<C, D>,
            >,
    {
        self.children_with((), child_layouter)
    }
}

impl<C: ControlBehavior<D>, D: ControlDomain, L: ArrangementLayouter> fmt::Debug
    for ControlLayout<C, D, L>
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ControlLayout").finish_non_exhaustive()
    }
}

/// A control while [`assemble_control`] puts its members into the outer arrangement.
///
/// It records which members were placed, because the finished control has to find them again.
struct ControlAssembly<'a, C: ControlBehavior<D>, D: ControlDomain> {
    content: &'a mut C,
    input: ControlLayoutInput<C, D>,
    children: ControlChildren<C, D>,
    placed_parts: Vec<PlacedPart<C>>,
}

impl<C: ControlBehavior<D>, D: ControlDomain> ControlAssembly<'_, C, D> {
    /// Returns the layout item of `member`, and records the member as placed.
    ///
    /// Panics if `member` was placed already.
    fn place(&mut self, member: LayoutMember<C, D>) -> &mut LayoutItem {
        match member {
            LayoutMember::Part(part) => {
                let placed = part(self.content);
                let item = placed.layout_item();
                assert!(
                    self.placed_parts.iter().all(|placed| placed.item != item),
                    "The layout of a control names a part more than once (ADR 0055)"
                );
                self.placed_parts.push(PlacedPart { part, item });
                placed.layout_item_mut()
            }
            LayoutMember::Children(layouter) => {
                self.children.create_arrangement(layouter, self.input)
            }
        }
    }
}

/// Creates a control from its parts.
///
/// `input` is what the child layouter needs to know about the control. Panics if `layout` names the
/// children or a part more than once.
pub fn assemble_control<C: ControlBehavior<D>, D: ControlDomain, L: ArrangementLayouter>(
    mut content: C,
    input: ControlLayoutInput<C, D>,
    layout: ControlLayout<C, D, L>,
) -> Control<C, D> {
    let mut assembly = ControlAssembly {
        content: &mut content,
        input,
        children: ControlChildren::new(),
        placed_parts: Vec::new(),
    };
    let mut outer = Arrangement::new(layout.layouter);
    for (index, (member, input)) in layout.members.into_iter().enumerate() {
        outer.insert_at(index.into(), assembly.place(member), input);
    }
    let outer_item = outer.into_layout_item();
    for anchored in layout.anchored_parts {
        let AnchoredPart {
            part,
            anchor,
            anchoring,
        } = anchored;
        assembly.place(LayoutMember::Part(part)).anchor_outpost(
            anchor,
            anchoring,
            outer_item.to_ref(),
        );
    }
    let ControlAssembly {
        children,
        placed_parts,
        ..
    } = assembly;
    let mut control = Control {
        content,
        children,
        outer_item,
        placed_parts,
    };
    control.outer_item.set_hit_target(control.id());
    control
}
