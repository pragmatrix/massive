//! Tests of assembled controls through the walks and the layout (ADR 0055).

use std::cell::RefCell;
use std::marker::PhantomData;
use std::num::NonZeroU32;

use winit::event::ElementState;
use winit::keyboard::{Key, ModifiersState};

use massive_animation::AnimationMode;
use massive_context::{self as task_context, FrameCycle};
use massive_geometry::{Color, PixelCamera, Point, Size3, SizePx, Transform, Vector3};
use massive_input::Direction;
use massive_layout::{ChildIndex, LayerRole, LayerSizing, Layered, Size, VStack};
use massive_motion::Instant;
use massive_renderer::RenderGeometry;
use massive_scene::{CameraRay, Change, LocationSpace, SceneChange, TransitionKind};
use massive_shapes::Shape;

use super::{AnyControl, Control, ControlId, ControlLayout, ControlLayoutMember, assemble_control};
use crate::arrangement_tree::current_layout::lay_out;
use crate::arrangement_tree::current_layout::test_task::{MOTION_PROFILE, with_layout_task};
use crate::arrangement_tree::{Anchoring, LayoutItem, LayoutItemRef, Leaf, Resizes};
use crate::control_behavior::{
    ControlBehavior, ControlDomain, FocusReason, Hittability, KeyDelivery, KeyOrder, KeyOutcome,
    NavigationColumn, OfferedKeyInput,
};
use crate::control_part::ControlPart;
use crate::key_input::KeyInput;
use crate::layouter::{
    ChildLayouter, Matrix, MatrixStyle, NoChildren, SlotInput, SlotPosition, SlotScale, SlotsInput,
    Visor, VisorInput, VisorStyle,
};
use crate::title_bar::{TitleBar, TitleBarHeight, TitleBarStyle};

#[tokio::test]
async fn a_key_ends_at_the_first_control_that_does_not_pass_it_on() {
    with_layout_task(async {
        let mut project = matrix("project", 1);
        let mut launcher = matrix("launcher", 1);
        let view = launcher
            .children
            .insert_at(0.into(), slot(0, 0), tile("view"));
        project.children.insert_at(0.into(), slot(0, 0), launcher);
        let mut desktop = matrix("desktop", 1);
        desktop.children.insert_at(0.into(), slot(0, 0), project);
        let offer = |desktop: &TestControl<Matrix>, order| {
            let asked = Asked::default();
            let delivery = desktop.offer_key_input(view, &key(), order, &asked);
            let consumer = match delivery {
                KeyDelivery::Consumed(consumer) => Some(consumer),
                KeyDelivery::Dropped => None,
                KeyDelivery::Forwarded { .. } => panic!("no test control forwards a key"),
            };
            (asked.into_inner(), consumer)
        };

        assert_eq!(
            offer(&desktop, KeyOrder::OutermostFirst),
            (
                vec![
                    AskedControl::ForInner("desktop"),
                    AskedControl::ForInner("project"),
                    AskedControl::ForInner("launcher"),
                    AskedControl::ForItself("view"),
                ],
                None
            )
        );

        let project = desktop.children[0.into()]
            .get_mut::<TestParts<Matrix>>()
            .expect("the project was inserted first");
        project.content.consumes_keys = true;

        assert_eq!(
            offer(&desktop, KeyOrder::OutermostFirst),
            (
                vec![
                    AskedControl::ForInner("desktop"),
                    AskedControl::ForInner("project"),
                ],
                Some("project")
            )
        );
        assert_eq!(
            offer(&desktop, KeyOrder::FocusedFirst),
            (
                vec![
                    AskedControl::ForItself("view"),
                    AskedControl::ForInner("launcher"),
                    AskedControl::ForInner("project"),
                ],
                Some("project")
            )
        );
    })
    .await;
}

#[tokio::test]
async fn a_dropped_control_is_not_found_and_does_not_keep_the_pointer() {
    with_layout_task(async {
        let mut root = matrix("root", 1);
        let dropped = root
            .children
            .insert_at(0.into(), slot(0, 0), tile("dropped"));
        show(&mut root);
        let ray = ray_at(50.0, 50.0);
        assert!(root.hit_test(&ray, Some(dropped)).is_some());

        drop(root.children.take(0.into()));

        assert!(root.find_control(dropped).is_none());
        assert_eq!(root.hit_test(&ray, Some(dropped)), None);
    })
    .await;
}

#[tokio::test]
async fn a_control_that_was_taken_out_finds_only_what_is_inside_it() {
    with_layout_task(async {
        let mut root = matrix("root", 1);
        let mut group = matrix("group", 1);
        let inside = group
            .children
            .insert_at(0.into(), slot(0, 0), tile("inside"));
        let group = root.children.insert_at(0.into(), slot(0, 0), group);

        let mut taken = root.children.take(0.into());

        assert!(root.find_control(group).is_none());
        assert!(root.find_control_mut(inside).is_none());
        let taken = taken
            .get_mut::<TestParts<Matrix>>()
            .expect("the group was taken");
        assert_eq!(found_inside(taken, inside), Some(inside));
        assert_eq!(found_inside(taken, root.id()), None);
    })
    .await;
}

#[tokio::test]
async fn a_moved_control_is_found_at_its_new_place_before_the_next_layout_run() {
    with_layout_task(async {
        let mut root = matrix("root", 2);
        let mut from = matrix("from", 1);
        let moved = from.children.insert_at(0.into(), slot(0, 0), tile("moved"));
        root.children.insert_at(0.into(), slot(0, 0), from);
        let to = matrix("to", 1);
        let to = root.children.insert_at(1.into(), slot(1, 0), to);
        show(&mut root);

        let control = group_mut(&mut root, 0).children.take(0.into());
        let group = group_mut(&mut root, 1);
        group.children.insert_at(0.into(), slot(0, 0), control);

        let path = root.path_to(moved).expect("the control is in the tree");
        let path: Vec<_> = path.iter().map(|control| control.id()).collect();
        assert_eq!(path, [root.id(), to, moved]);
    })
    .await;
}

/// The control in the middle has a child at its left half. Behind it is the outermost one.
#[tokio::test]
async fn a_ray_hits_exactly_the_hittable_controls_and_otherwise_the_one_behind() {
    use Hittability::{All, AllButItself};

    with_layout_task(async {
        for (hittable, left, right) in [
            (All, "child", "middle"),
            (AllButItself, "child", "outermost"),
        ] {
            let mut middle = matrix("middle", 2);
            let child = tile("child");
            middle.children.insert_at(0.into(), slot(0, 0), child);
            middle.content.hittable = hittable;
            let mut outermost = matrix("outermost", 1);
            outermost.set_slot_width(2 * SLOT);
            outermost.children.insert_at(0.into(), slot(0, 0), middle);
            show(&mut outermost);

            let hit_at = |x| {
                let (control, _) = outermost.hit_test(&ray_at(x, 50.0), None)?;
                name_of(outermost.find_control(control)?)
            };

            assert_eq!(
                (hit_at(50.0), hit_at(150.0)),
                (Some(left), Some(right)),
                "{hittable:?}"
            );
        }
    })
    .await;
}

#[tokio::test]
async fn a_control_around_a_single_control_has_an_id_of_its_own() {
    with_layout_task(async {
        let wrapped = tile("wrapped");
        let wrapped_id = wrapped.id();
        let member = ControlLayoutMember::part(|wrapper: &mut Wrapper| &mut wrapper.wrapped);

        let wrapper: Control<Wrapper, TestDomain> =
            assemble_control(Wrapper { wrapped }, (), ControlLayout::only(member));

        assert_ne!(wrapper.id(), wrapped_id);
    })
    .await;
}

/// The id of the held control would lead nowhere, because no walk finds it.
#[tokio::test]
async fn a_ray_hits_the_control_that_holds_another_as_a_part() {
    with_layout_task(async {
        let wrapped = tile("wrapped");
        let member = ControlLayoutMember::part(|wrapper: &mut Wrapper| &mut wrapper.wrapped);
        let layout = ControlLayout::only(member);
        let mut wrapper: Control<Wrapper, TestDomain> =
            assemble_control(Wrapper { wrapped }, (), layout);
        show(&mut wrapper);

        let hit = wrapper.hit_test(&ray_at(50.0, 50.0), None);

        assert_eq!(hit.map(|(control, _)| control), Some(wrapper.id()));
    })
    .await;
}

#[tokio::test]
async fn a_walk_from_an_inner_control_finds_only_what_is_inside_it() {
    with_layout_task(async {
        let mut root = matrix("root", 2);
        let mut group = matrix("group", 1);
        let inside = group
            .children
            .insert_at(0.into(), slot(0, 0), tile("inside"));
        root.children.insert_at(0.into(), slot(0, 0), group);
        let beside = root
            .children
            .insert_at(1.into(), slot(1, 0), tile("beside"));
        show(&mut root);
        let mut covering = tile("covering");
        covering
            .layout_item_mut()
            .anchor_to(LocationSpace::World, at_depth(10.0));
        lay_out_frame(&mut covering);
        let root_id = root.id();
        let group = group_mut(&mut root, 0);

        assert_eq!(found_inside(group, group.id()), Some(group.id()));
        assert_eq!(found_inside(group, inside), Some(inside));
        assert_eq!(found_inside(group, beside), None);
        assert_eq!(found_inside(group, root_id), None);
        let hit = group.hit_test(&ray_at(50.0, 50.0), None);
        assert_eq!(hit.map(|(control, _)| control), Some(inside));
    })
    .await;
}

#[tokio::test]
async fn a_ray_that_hits_nothing_inside_a_control_hits_the_control() {
    with_layout_task(async {
        let mut root = matrix("root", 2);
        root.children.insert_at(0.into(), slot(0, 0), tile("child"));
        show(&mut root);

        // The second one is beside the control.
        for x in [150.0, 300.0] {
            let (control, position) = root
                .hit_test(&ray_at(x, 50.0), None)
                .expect("the plane of the control is hit");
            assert_eq!(control, root.id());
            assert!((position - Vector3::new(x, 50.0, 0.0)).length() < 1e-6);
        }
    })
    .await;
}

#[tokio::test]
async fn a_child_inserted_between_two_others_is_placed_between_them() {
    with_layout_task(async {
        let mut visor = visor("visor");
        let left = visor.children.insert_at(0.into(), 'l', tile("left"));
        let right = visor.children.insert_at(1.into(), 'r', tile("right"));
        visor
            .children
            .update_input(|visor| visor.is_expanded = true);
        show(&mut visor);

        let middle = visor.children.insert_at(1.into(), 'm', tile("middle"));
        lay_out_frame(&mut visor);

        let [left_x, middle_x, right_x] = [left, middle, right].map(|child| {
            let target = child.layout_item().target_box();
            target
                .expect("every child is placed")
                .bounds
                .transform
                .translate
                .x
        });
        assert!(left_x < middle_x && middle_x < right_x);
        assert_eq!(
            [left, middle, right].map(|child| visor.children.index_of(child)),
            [0, 1, 2].map(|index| Some(index.into()))
        );
    })
    .await;
}

#[tokio::test]
async fn a_child_is_remembered_at_another_index_and_forgotten_once_it_is_taken() {
    with_layout_task(async {
        let mut root = matrix("root", 3);
        let mut group = matrix("group", 1);
        let focused = group
            .children
            .insert_at(0.into(), slot(0, 0), tile("focused"));
        root.children.insert_at(0.into(), slot(1, 0), group);
        root.remember_focus(focused);

        root.children
            .insert_at(0.into(), slot(0, 0), tile("before"));

        assert_eq!(root.children.last_focused(), Some(1.into()));
        let group = group_mut(&mut root, 1);
        assert_eq!(group.children.last_focused(), Some(0.into()));

        let group = root.children.take(1.into());
        assert_eq!(root.children.last_focused(), None);

        root.children.insert_at(1.into(), slot(1, 0), group);
        assert_eq!(root.children.last_focused(), None);
    })
    .await;
}

#[tokio::test]
async fn a_layout_input_stays_with_its_child_when_children_move() {
    with_layout_task(async {
        let mut visor = visor("visor");
        for (index, name) in ["a", "b", "c"].into_iter().enumerate() {
            let input = name.chars().next().expect("every name has a letter");
            visor.children.insert_at(index.into(), input, tile(name));
        }
        let names_and_inputs = |visor: &TestControl<Visor<char>>| -> Vec<_> {
            let name = |child| name_of(child).expect("every child is a tile");
            let names = visor.children.iter().map(name);
            names
                .enumerate()
                .map(|(index, name)| (name, visor.children.child_input(index.into())))
                .collect()
        };

        let taken = visor.children.take(1.into());
        assert_eq!(names_and_inputs(&visor), [("a", 'a'), ("c", 'c')]);

        visor.children.insert_at(0.into(), 'b', taken);
        assert_eq!(
            names_and_inputs(&visor),
            [("b", 'b'), ("a", 'a'), ("c", 'c')]
        );
    })
    .await;
}

/// When fewer items were resized than there are children, the sizes take another way through the
/// children.
#[tokio::test]
async fn a_new_size_reaches_one_of_many_children() {
    with_layout_task(async {
        let mut root = matrix("root", 20);
        for index in 0..20 {
            let mut group = matrix("group", 1);
            group
                .children
                .insert_at(0.into(), slot(0, 0), tile("child"));
            let position = slot(index as u32, 0);
            root.children.insert_at(index.into(), position, group);
        }
        show(&mut root);

        let resized = |root: &mut TestControl<Matrix>| -> ControlId {
            let child = group_mut(root, 13).children[0.into()].get_mut::<TestParts<NoChildren>>();
            let child = child.expect("every group holds a tile");
            child.content.plate.set_size([50, 50]);
            child.id()
        };
        let resized = resized(&mut root);
        lay_out_frame(&mut root);

        let resized = root.find_control(resized).expect("it is in the tree");
        let resized = resized
            .get::<TestParts<NoChildren>>()
            .expect("it is a tile");
        assert_eq!(
            resized.content.plate.size,
            Some(Size3::from(Size([50, 50, 0])))
        );
    })
    .await;
}

/// The title bar of a hidden panel takes its new width at once. Otherwise, a visor that expands
/// meanwhile would show it at a width in between.
#[tokio::test]
async fn a_title_bar_resized_in_a_collapsed_visor_shows_its_new_width_when_the_visor_expands() {
    const HIDDEN: Color = Color::rgb_u32(0xff0000);

    with_layout_task(async {
        task_context::fonts()
            .load_font(FONT)
            .expect("the bundled font is valid");
        let mut visor = visor("visor");
        let shown = titled_panel(Color::BLACK);
        visor.children.insert_at(0.into(), 's', shown);
        let hidden = titled_panel(HIDDEN);
        let hidden = visor.children.insert_at(1.into(), 'h', hidden);
        show(&mut visor);
        take_scene_changes();
        let front = visor.children[0.into()].id();
        let place_of = |control: ControlId| {
            let target = control.layout_item().target_box();
            target.expect("a layout run placed it").bounds.transform
        };
        assert_eq!(place_of(hidden), place_of(front));

        for child in visor.children.iter_mut() {
            let panel = child.get_mut::<TitledPanel>().expect("it is a panel");
            panel.content.body.set_size([150, 20]);
        }
        let resized_at = lay_out_frame(&mut visor);
        let mut changes = take_scene_changes();
        advance_movements_to(resized_at + MOTION_PROFILE.duration / 4);
        visor
            .children
            .update_input(|visor| visor.is_expanded = true);
        lay_out_frame(&mut visor);
        let expanding_changes = take_scene_changes();

        let kinds: Vec<_> = transitions_of(&expanding_changes, hidden).collect();
        assert!(
            matches!(&kinds[..], [TransitionKind::Animate(_)]),
            "the panel moves on from the front: {kinds:?}"
        );
        changes.extend(expanding_changes);
        assert_eq!(last_drawn_width(&changes, HIDDEN), Some(150.0));
    })
    .await;
}

#[tokio::test]
async fn zoom_in_goes_one_step_only() {
    with_layout_task(async {
        let mut group = matrix("group", 1);
        group
            .children
            .insert_at(0.into(), slot(0, 0), tile("inside"));
        let mut root = matrix("root", 1);
        let group = root.children.insert_at(0.into(), slot(0, 0), group);

        let focused = root.find_control_to_focus(FocusReason::ZoomingIn);

        assert_eq!(focused, Some(group));
    })
    .await;
}

#[tokio::test]
async fn an_arrow_key_leaves_nested_matrices_from_the_inside_out() {
    with_layout_task(async {
        let NestedMatrices {
            root,
            d,
            labs,
            b,
            c,
            ..
        } = NestedMatrices::new();

        // Nothing is above `inner` in its column or beyond, so the row above it is searched.
        assert_eq!(
            root.find_focus_after_arrow(c, Direction::Up, None),
            Some((b, Some(column_in(labs, 1))))
        );
        assert_eq!(
            root.find_focus_after_arrow(b, Direction::Up, None),
            Some((d, Some(column_in(root.id(), 3))))
        );
    })
    .await;
}

#[tokio::test]
async fn a_navigation_column_counts_only_in_the_matrix_it_was_set_in() {
    with_layout_task(async {
        let NestedMatrices {
            root,
            a,
            d,
            labs,
            b,
            ..
        } = NestedMatrices::new();

        assert_eq!(
            root.find_focus_after_arrow(b, Direction::Up, Some(column_in(labs, 0))),
            Some((d, Some(column_in(root.id(), 3))))
        );
        let root_column = Some(column_in(root.id(), 0));
        assert_eq!(
            root.find_focus_after_arrow(b, Direction::Up, root_column),
            Some((a, root_column))
        );
    })
    .await;
}

#[tokio::test]
async fn an_arrow_key_without_a_neighbor_in_any_matrix_finds_nothing() {
    with_layout_task(async {
        let NestedMatrices { root, c, .. } = NestedMatrices::new();

        assert_eq!(root.find_focus_after_arrow(c, Direction::Right, None), None);
        assert_eq!(root.find_focus_after_arrow(c, Direction::Down, None), None);
    })
    .await;
}

#[tokio::test]
async fn an_arrow_key_stays_in_the_matrix_that_has_a_neighbor() {
    with_layout_task(async {
        let NestedMatrices {
            root,
            labs,
            b,
            inner,
            ..
        } = NestedMatrices::new();

        assert_eq!(
            root.find_focus_after_arrow(b, Direction::Down, None),
            Some((inner, Some(column_in(labs, 0))))
        );
    })
    .await;
}

/// The tree of the navigation tests. `inner` is in a matrix of its own, and that in another one.
///
/// ```text
/// root:   a  .  .  d       labs:  b  .      inner:  c
///         .  .  .  labs           .  inner
/// ```
struct NestedMatrices {
    root: TestControl<Matrix>,
    a: ControlId,
    d: ControlId,
    labs: ControlId,
    b: ControlId,
    inner: ControlId,
    c: ControlId,
}

impl NestedMatrices {
    fn new() -> Self {
        let mut inner = matrix("inner", 1);
        let c = inner.children.insert_at(0.into(), slot(0, 0), tile("c"));
        let mut labs = matrix("labs", 2);
        let b = labs.children.insert_at(0.into(), slot(0, 0), tile("b"));
        let inner = labs.children.insert_at(1.into(), slot(1, 1), inner);
        let mut root = matrix("root", 4);
        let a = root.children.insert_at(0.into(), slot(0, 0), tile("a"));
        let d = root.children.insert_at(1.into(), slot(3, 0), tile("d"));
        let labs = root.children.insert_at(2.into(), slot(3, 1), labs);
        Self {
            root,
            a,
            d,
            labs,
            b,
            inner,
            c,
        }
    }
}

/// The types of the control trees in these tests.
#[derive(Debug)]
struct TestDomain;

impl ControlDomain for TestDomain {
    /// The name of the control that consumed a key.
    type Command = &'static str;
    type KeyFacts = Asked;
    type ZoomLevel = ();
}

/// The controls that were asked for a key, in their order.
type Asked = RefCell<Vec<AskedControl>>;

/// The name of a control that was asked for a key, and whether the key was for that control itself
/// or for one inside it.
#[derive(Debug, PartialEq, Eq)]
enum AskedControl {
    ForItself(&'static str),
    ForInner(&'static str),
}

/// A control with a name, a box of its own, and children that an `L` arranges.
type TestControl<L> = Control<TestParts<L>, TestDomain>;

#[derive(Debug)]
struct TestParts<L> {
    name: &'static str,
    consumes_keys: bool,
    hittable: Hittability,
    /// The box that a ray can hit, behind the children.
    plate: Plate,
    layouter: PhantomData<fn(L)>,
}

impl<L: ChildLayouter> ControlBehavior<TestDomain> for TestParts<L> {
    type ChildLayouter = L;

    fn handle_key_input(
        control: &Control<Self, TestDomain>,
        key: &OfferedKeyInput<TestDomain>,
    ) -> KeyOutcome<&'static str> {
        let name = control.content.name;
        key.facts.borrow_mut().push(AskedControl::ForItself(name));
        control.content.key_outcome()
    }

    fn handle_key_input_for_inner_control(
        control: &Control<Self, TestDomain>,
        key: &OfferedKeyInput<TestDomain>,
    ) -> KeyOutcome<&'static str> {
        let name = control.content.name;
        key.facts.borrow_mut().push(AskedControl::ForInner(name));
        control.content.key_outcome()
    }

    fn find_child_to_focus(
        control: &Control<Self, TestDomain>,
        reason: FocusReason,
    ) -> Option<ChildIndex> {
        match reason {
            FocusReason::ZoomingIn => (!control.children.is_empty()).then(|| 0.into()),
            FocusReason::Moving(_) | FocusReason::Entering | FocusReason::Replacing => {
                control.children.last_focused()
            }
        }
    }

    fn hittability(control: &Control<Self, TestDomain>) -> Hittability {
        control.content.hittable
    }
}

impl<L: ChildLayouter> TestParts<L> {
    fn key_outcome(&self) -> KeyOutcome<&'static str> {
        if self.consumes_keys {
            KeyOutcome::Consumed(self.name)
        } else {
            KeyOutcome::Pass
        }
    }

    fn plate(&mut self) -> &mut dyn ControlPart {
        &mut self.plate
    }
}

/// A control that holds another one as a part.
#[derive(Debug)]
struct Wrapper {
    wrapped: TestControl<NoChildren>,
}

impl ControlBehavior<TestDomain> for Wrapper {
    type ChildLayouter = NoChildren;
}

/// A title bar above a box that sets its width.
#[derive(Debug)]
struct TitledPanel {
    bar: TitleBar,
    body: Plate,
}

impl ControlBehavior<TestDomain> for TitledPanel {
    type ChildLayouter = NoChildren;
}

impl TitledPanel {
    fn bar(&mut self) -> &mut dyn ControlPart {
        &mut self.bar
    }

    fn body(&mut self) -> &mut dyn ControlPart {
        &mut self.body
    }
}

/// A part that keeps the size it got.
#[derive(Debug)]
struct Plate {
    item: Leaf,
    size: Option<Size3>,
}

impl Plate {
    fn new([width, height]: [u32; 2]) -> Self {
        Self {
            item: Leaf::new(Size([width, height, 0])),
            size: None,
        }
    }

    fn set_size(&mut self, [width, height]: [u32; 2]) {
        self.item.set_measured(Size([width, height, 0]));
    }
}

impl ControlPart for Plate {
    fn layout_item(&self) -> LayoutItemRef {
        self.item.to_ref()
    }

    fn layout_item_mut(&mut self) -> &mut LayoutItem {
        &mut self.item
    }

    fn apply_layout(&mut self, resizes: &mut Resizes) {
        if let Some(resize) = resizes.take(&self.item) {
            self.size = Some(resize.apply(|size| size));
        }
    }
}

const FONT: &[u8] = include_bytes!(
    "../../../assets/fonts/JetBrainsMono-2.304/fonts/variable/JetBrainsMono[wght].ttf"
);

/// The width and height of a slot, and of a control without children.
const SLOT: u32 = 100;

/// Creates a control without children.
fn tile(name: &'static str) -> TestControl<NoChildren> {
    let member = ControlLayoutMember::part(TestParts::plate);
    assemble_control(parts(name, [SLOT, SLOT]), (), ControlLayout::only(member))
}

/// Creates a control with a matrix of slots without gaps, as large as one row of them.
fn matrix(name: &'static str, column_count: u32) -> TestControl<Matrix> {
    let style = MatrixStyle { spacing: [0, 0] };
    let input = SlotsInput {
        column_count: NonZeroU32::new(column_count).expect("a matrix has a column"),
        slot_extent: SizePx::new(SLOT, SLOT),
    };
    children_on_plate(
        parts(name, [column_count * SLOT, SLOT]),
        input,
        Matrix::new(style),
    )
}

impl TestControl<Matrix> {
    /// Makes the slots `width` wide, and the control as large as one slot.
    fn set_slot_width(&mut self, width: u32) {
        self.content.plate.set_size([width, SLOT]);
        self.children
            .update_input(|slots| slots.slot_extent.width = width);
    }
}

/// Creates a control with a collapsed visor, whose center is its first child.
fn visor(name: &'static str) -> TestControl<Visor<char>> {
    let style = VisorStyle {
        max_arc_radians: 1.0,
        arc_softness_child_count: 4.0,
    };
    let input = VisorInput {
        center: None,
        is_expanded: false,
    };
    children_on_plate(parts(name, [2 * SLOT, SLOT]), input, Visor::new(style))
}

fn children_on_plate<L: ChildLayouter>(
    parts: TestParts<L>,
    input: L::ControlLayoutInput,
    layouter: L,
) -> TestControl<L> {
    let members = [
        (
            ControlLayoutMember::part(TestParts::plate),
            LayerRole::Primary,
        ),
        (ControlLayoutMember::children(layouter), LayerRole::Other),
    ];
    let layered = Layered::new(LayerSizing::PrimaryChild);
    assemble_control(parts, input, ControlLayout::arranged(layered, members))
}

fn parts<L>(name: &'static str, size: [u32; 2]) -> TestParts<L> {
    TestParts {
        name,
        consumes_keys: false,
        hittable: Hittability::All,
        plate: Plate::new(size),
        layouter: PhantomData,
    }
}

/// Creates a panel that is 100 wide and whose title bar has the given background.
fn titled_panel(background_color: Color) -> Control<TitledPanel, TestDomain> {
    let style = TitleBarStyle {
        background_color,
        text_color: Color::WHITE,
        font_size: 16.0,
        indent: 0.0,
        height: TitleBarHeight::Fixed(20),
        color_motion_profile: MOTION_PROFILE,
    };
    let panel = TitledPanel {
        bar: TitleBar::new(style, ""),
        body: Plate::new([100, 20]),
    };
    let members = [
        ControlLayoutMember::part(TitledPanel::bar),
        ControlLayoutMember::part(TitledPanel::body),
    ];
    let layout = ControlLayout::stacked(VStack::default(), members);
    assemble_control(panel, (), layout)
}

fn slot(column: u32, row: u32) -> SlotInput {
    SlotInput {
        position: SlotPosition::new(column, row),
        scale: SlotScale::Unscaled,
    }
}

fn column_in(parent: ControlId, column: u32) -> NavigationColumn {
    NavigationColumn { parent, column }
}

/// Returns the child at `index`, which is a control with a matrix.
fn group_mut(root: &mut TestControl<Matrix>, index: usize) -> &mut TestControl<Matrix> {
    root.children[index.into()]
        .get_mut()
        .expect("the child has a matrix")
}

/// Returns the id of the control that a walk from `start` to `control` ends at.
fn found_inside(start: &TestControl<Matrix>, control: ControlId) -> Option<ControlId> {
    start.find_control(control).map(|found| found.id())
}

fn name_of(control: &dyn AnyControl<TestDomain>) -> Option<&'static str> {
    let of_tile = || Some(control.get::<TestParts<NoChildren>>()?.content.name);
    let of_matrix = || Some(control.get::<TestParts<Matrix>>()?.content.name);
    of_tile().or_else(of_matrix)
}

/// Places `root` at the origin of the world.
fn show(root: &mut impl ControlPart) {
    root.layout_item_mut()
        .anchor_to(LocationSpace::World, at_depth(0.0));
    lay_out_frame(root);
}

/// Returns the anchoring that puts the origin of a control `z` in front of the world's origin.
fn at_depth(z: f64) -> Anchoring {
    Anchoring {
        transform: Transform::from_translation((0.0, 0.0, z)),
        ..Anchoring::default()
    }
}

/// Runs layout and the size walk in an animating frame. Returns the frame's animation time.
fn lay_out_frame(root: &mut impl ControlPart) -> Instant {
    let frame = FrameCycle::begin();
    assert_eq!(task_context::animation_mode(), AnimationMode::Animate);
    lay_out(&mut Resizes::default(), |resizes| {
        root.apply_layout(resizes)
    });
    let (animation_time, _) = frame.end();
    animation_time
}

/// Advances the movements for a display refresh at `time`, as a task does before its next frame.
fn advance_movements_to(time: Instant) {
    task_context::with_animation_and_movement(|animation, movements| {
        animation.upgrade_to_refresh_cycle(time);
        movements.apply_animations(animation.animation_time());
    });
}

/// Returns the ray under the point `x` right of and `y` below the origin of the world, in a window
/// that shows one unit as one pixel.
fn ray_at(x: f64, y: f64) -> CameraRay {
    let geometry = RenderGeometry::new(SizePx::new(1000, 700), PixelCamera::default());
    let ray = geometry.camera_ray(Point::new(500.0 + x, 350.0 + y));
    ray.expect("the window is not empty")
}

fn key() -> KeyInput {
    KeyInput::new(
        Key::Character("a".into()),
        ElementState::Pressed,
        false,
        ModifiersState::empty(),
    )
}

fn take_scene_changes() -> Vec<SceneChange> {
    task_context::take_changes::<SceneChange>().release()
}

/// Returns how `changes` move `control`.
fn transitions_of(
    changes: &[SceneChange],
    control: ControlId,
) -> impl Iterator<Item = TransitionKind> {
    let location = control.layout_item().location();
    changes.iter().filter_map(move |change| match change {
        SceneChange::LocationTransition(transition) if transition.id == location => {
            Some(transition.kind)
        }
        _ => None,
    })
}

/// Returns the width of the last rectangle of `color` that `changes` draw.
fn last_drawn_width(changes: &[SceneChange], color: Color) -> Option<f64> {
    changes.iter().rev().find_map(|change| {
        let SceneChange::Visual(Change::Create(_, visual) | Change::Update(_, visual)) = change
        else {
            return None;
        };
        match &*visual.shapes {
            [Shape::Rect(rect)] if rect.color == color => Some(rect.rect.size().width),
            _ => None,
        }
    })
}
