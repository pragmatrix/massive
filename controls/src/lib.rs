//! What an application builds its user interface from: controls, their layout on screen, and the
//! way of input events to them.
//!
//! # Terms
//!
//! A **layout item** ([`LayoutItem`]) is a box with a place in the scene. It states its own size
//! ([`Leaf`]) or arranges other layout items ([`Arrangement`]). All layout items of a task form its
//! **arrangement tree**. [`current_layout`] installs it, lays it out, and finds the layout item
//! under the pointer.
//!
//! A **control part** ([`ControlPart`]) is anything a layout can place, such as a title bar. It
//! owns its state, its visuals, and its layout items (ADR 0052).
//!
//! A **control** ([`Control`]) is assembled from its parts, its behavior, and its layout, and holds
//! its child controls (ADR 0055). Its **behavior** ([`ControlBehavior`]) decides how it reacts,
//! such as to a key. Its **control layout** ([`ControlLayout`]) says where its parts and its
//! children go. A **child layouter** ([`ChildLayouter`]) arranges the children, such as a
//! [`Matrix`] or a [`Visor`].
//!
//! A **control id** ([`ControlId`]) identifies a control wherever it moves. The controls that are
//! nested in each other share a **control domain** ([`ControlDomain`]), which names the types that
//! they all use, such as their commands.
//!
//! A **target** is what the application calls the thing that has the focus or receives an event.
//! The crate does not know what targets are, so it takes their type as a parameter. A layout item
//! names its target as its **hit target** ([`LayoutItem::set_hit_target`]).
//!
//! The **event router** ([`EventRouter`]) decides which target an input event goes to, and when the
//! pointer moves on to another target. [`convert_to_targeted_events`] turns such a focus change
//! into the events of every target that it leaves or enters.
//!
//! # Ready-made parts
//!
//! [`TitleBar`], [`Badge`], and [`HoverOutline`] take their colors, sizes, and motions as a style
//! when they are created. [`AnimatedBox`] moves, resizes, and fades what a control draws.
//! [`ElidedText`] shortens a line of text to the width that a control has for it.
//!
//! To write a control part, import the [`prelude`]. The task has to run with a context from
//! `massive-context`.

mod animated_box;
mod arrangement_tree;
mod badge;
mod camera_framing;
mod child_layouter;
mod control;
mod control_behavior;
mod control_part;
#[cfg(test)]
mod counting_allocator;
mod decal_orders;
mod elided_text;
mod event_router;
mod focus_path;
mod hover_outline;
mod key_input;
pub mod prelude;
mod targeted_event;
mod title_bar;

pub use animated_box::AnimatedBox;
pub use arrangement_tree::*;
pub use badge::{Badge, BadgeStyle};
pub use camera_framing::{OverviewBounds, pixel_perfect_camera};
pub use child_layouter::{
    ChildLayouter, ControlLayoutInputs, Matrix, MatrixPoint, MatrixRect, MatrixStyle, MatrixUnit,
    NoChildren, SingleChild, SlotInput, SlotPosition, SlotScale, SlotsInput, Visor, VisorInput,
    VisorStyle,
};
pub use control::{
    AnyControl, ChildLayoutInput, Control, ControlChildren, ControlId, ControlLayout,
    ControlLayoutInput, ControlLayoutMember, ControlPath, assemble_control,
};
pub use control_behavior::{
    CameraContext, ControlBehavior, ControlDomain, FocusReason, Hittability, KeyDelivery, KeyOrder,
    KeyOutcome, NavigationColumn, OfferedKeyInput,
};
pub use control_part::ControlPart;
pub use elided_text::{ElidedPart, ElidedText};
pub use event_router::*;
pub use focus_path::*;
pub use hover_outline::{HoverOutline, HoverOutlineStyle};
pub use key_input::KeyInput;
pub use targeted_event::*;
pub use title_bar::{TitleBar, TitleBarHeight, TitleBarStyle};
