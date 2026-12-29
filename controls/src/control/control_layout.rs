use std::fmt;

use massive_layout::{ArrangementLayouter, VStack};

use super::{
    AnyChildLayouter, ChildLayoutInput, Control, ControlChildren, ControlLayoutInput, PartAccess,
    PlacedPart,
};
use crate::arrangement_tree::{Anchor, Anchoring, Arrangement, LayoutItem};
use crate::child_layouter::ChildLayouter;
use crate::control_behavior::{ControlBehavior, ControlDomain};
use crate::control_part::ControlPart;

/// How the parts and the children of a control are arranged.
///
/// It is stated apart from the parts, so the same parts can be arranged differently.
pub struct ControlLayout<C: ControlBehavior<D>, D: ControlDomain> {
    arrange_members: ArrangeMembers<C, D>,
    anchored_parts: Vec<AnchoredPart<C>>,
}

/// Creates the outer arrangement with all members in it.
///
/// It is a function, because only the place that creates it knows the type of the arrangement
/// layouter.
type ArrangeMembers<C, D> = Box<dyn FnOnce(&mut ControlAssembly<'_, C, D>) -> LayoutItem>;

/// A part that the layout puts at an anchor instead of into the outer arrangement.
struct AnchoredPart<C> {
    part: PartAccess<C>,
    anchor: Anchor,
    anchoring: Anchoring,
}

impl<C: ControlBehavior<D>, D: ControlDomain> ControlLayout<C, D> {
    /// Creates the layout of a control that consists of one member.
    ///
    /// The control still has an outermost layout item of its own.
    pub fn only(member: ControlLayoutMember<C, D>) -> Self {
        Self::stacked(VStack::default(), [member])
    }

    /// Creates a layout with the members above each other, from top to bottom.
    pub fn stacked(
        stack: VStack,
        members: impl IntoIterator<Item = ControlLayoutMember<C, D>>,
    ) -> Self {
        Self::arranged(stack, members.into_iter().map(|member| (member, ())))
    }

    /// Creates a layout with the members arranged by `layouter`.
    ///
    /// Each member comes with what the layouter needs to know about it.
    pub fn arranged<L: ArrangementLayouter>(
        layouter: L,
        members: impl IntoIterator<Item = (ControlLayoutMember<C, D>, L::ChildInput)>,
    ) -> Self {
        let members: Vec<_> = members.into_iter().collect();
        Self {
            arrange_members: Box::new(move |assembly| {
                let mut outer = Arrangement::new(layouter);
                for (index, (member, input)) in members.into_iter().enumerate() {
                    outer.insert_at(index.into(), assembly.place(member), input);
                }
                outer.into_layout_item()
            }),
            anchored_parts: Vec::new(),
        }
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

impl<C: ControlBehavior<D>, D: ControlDomain> fmt::Debug for ControlLayout<C, D> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ControlLayout").finish_non_exhaustive()
    }
}

/// One member of a control's layout: a part, or all children together.
///
/// Without it, a layout could not place the children between two parts.
pub struct ControlLayoutMember<C: ControlBehavior<D>, D: ControlDomain>(LayoutMemberKind<C, D>);

/// Which member of the layout a [`ControlLayoutMember`] stands for.
///
/// Without it, the variants would be public, and with them how a member is stored.
enum LayoutMemberKind<C: ControlBehavior<D>, D: ControlDomain> {
    Part(PartAccess<C>),
    Children(Box<AnyChildLayouter<C, D>>),
}

impl<C: ControlBehavior<D>, D: ControlDomain> ControlLayoutMember<C, D> {
    /// Creates a member from the part that `part` returns.
    pub fn part(part: fn(&mut C) -> &mut dyn ControlPart) -> Self {
        Self(LayoutMemberKind::Part(part))
    }

    /// Creates the member that holds all children, arranged by `layouter`.
    pub fn children<L>(layouter: L) -> Self
    where
        L: ChildLayouter<
                ControlLayoutInput = ControlLayoutInput<C, D>,
                ChildLayoutInput = ChildLayoutInput<C, D>,
            >,
    {
        Self(LayoutMemberKind::Children(Box::new(layouter)))
    }
}

impl<C: ControlBehavior<D>, D: ControlDomain> fmt::Debug for ControlLayoutMember<C, D> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.0 {
            LayoutMemberKind::Part(_) => "ControlLayoutMember::part",
            LayoutMemberKind::Children(_) => "ControlLayoutMember::children",
        })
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
    fn place(&mut self, member: ControlLayoutMember<C, D>) -> &mut LayoutItem {
        match member.0 {
            LayoutMemberKind::Part(part) => {
                let placed = part(self.content);
                let item = placed.layout_item();
                assert!(
                    self.placed_parts.iter().all(|placed| placed.item != item),
                    "The layout of a control names a part more than once (ADR 0055)"
                );
                self.placed_parts.push(PlacedPart { part, item });
                placed.layout_item_mut()
            }
            LayoutMemberKind::Children(layouter) => {
                self.children.create_arrangement(layouter, self.input)
            }
        }
    }
}

/// Creates a control from its parts.
///
/// `input` is what the child layouter needs to know about the control. Panics if `layout` names the
/// children or a part more than once.
pub fn assemble_control<C: ControlBehavior<D>, D: ControlDomain>(
    mut content: C,
    input: ControlLayoutInput<C, D>,
    layout: ControlLayout<C, D>,
) -> Control<C, D> {
    let mut assembly = ControlAssembly {
        content: &mut content,
        input,
        children: ControlChildren::new(),
        placed_parts: Vec::new(),
    };
    let outer_item = (layout.arrange_members)(&mut assembly);
    for anchored in layout.anchored_parts {
        let AnchoredPart {
            part,
            anchor,
            anchoring,
        } = anchored;
        assembly
            .place(ControlLayoutMember::part(part))
            .anchor_outpost(anchor, anchoring, outer_item.to_ref());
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
