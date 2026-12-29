//! What the control tree costs in the size of a large desktop, criterion-timed (ADR 0055).
//!
//! The root project holds 200 launchers with one instance and one view each, and five projects
//! inside each other, the innermost of which holds one more launcher. Every control is hittable. The
//! controls draw nothing, so the figures are those of the tree and not of what a control shows.
//!
//! "flat" is the view of a launcher in the root project. "nested" is the one inside the five
//! projects.
//!
//! The size benchmarks time the layout run and the size walk with [`Instant`], because the changes
//! that cause them must not count. A pair of time stamps is part of each of their figures.
//!
//! Creating an instance is counted in allocations and printed first.
//!
//! Run with: `cargo bench -p massive-controls --bench control_tree`.

#[path = "../src/counting_allocator.rs"]
mod counting_allocator;

use std::hint::black_box;
use std::num::NonZeroU32;
use std::time::{Duration, Instant};

use criterion::{Criterion, criterion_group, criterion_main};
use tokio::runtime;
use winit::event::{DeviceId, ElementState};
use winit::keyboard::{Key, KeyCode, KeyLocation, ModifiersState, PhysicalKey};

use massive_animation::{AnimationCoordinator, MovementRuntime};
use massive_context::{self as task_context, TaskContext};
use massive_controls::layouter::{
    Matrix, MatrixStyle, NoChildren, SingleChild, SlotInput, SlotPosition, SlotScale, SlotsInput,
    Visor, VisorInput, VisorStyle,
};
use massive_controls::prelude::*;
use massive_controls::{
    Control, ControlBehavior, ControlDomain, ControlId, ControlLayout, ControlLayoutMember,
    KeyInput, KeyOrder, assemble_control, current_layout,
};
use massive_geometry::{PixelCamera, Point, Size3};
use massive_input::{KeyEvent, ViewEvent};
use massive_layout::{LayerRole, LayerSizing, Layered, VStack};
use massive_motion::{Interpolation, MotionProfile};
use massive_renderer::RenderGeometry;
use massive_scene::{AnyCollector, CameraRay, LocationSpace, SceneChange};
use massive_shapes::{FontManager, ShapingEngineKind};

use counting_allocator::allocations_of;

/// How many launchers the root project holds.
///
/// It is an estimate of a desktop that is larger than any in use. The figures of ADR 0055 are for
/// this number.
const LAUNCHER_COUNT: u32 = 200;

/// How many projects are around the nested launcher, besides the root project. It is an estimate
/// like [`LAUNCHER_COUNT`].
const NESTED_PROJECT_COUNT: u32 = 5;

/// The width and height of a slot, and the width of what is in it. The figures do not depend on it.
const SLOT: u32 = 100;

/// How long criterion measures each operation, besides its warmup.
const MEASUREMENT: Duration = Duration::from_secs(2);

fn bench(criterion: &mut Criterion) {
    let runtime = runtime::Builder::new_current_thread()
        .build()
        .expect("a runtime without drivers starts");
    let context = TaskContext::new(
        AnyCollector::for_type::<SceneChange>(),
        AnimationCoordinator::new(),
        MovementRuntime::default(),
        FontManager::bare(ShapingEngineKind::available()[0]).new_shaping_context(),
    );
    let motion_profile = MotionProfile::new(Duration::from_millis(250), Interpolation::CubicOut);
    let layout = current_layout::install(motion_profile, async {
        // Without animations, a layout run does not depend on the time that has passed.
        let _snap = task_context::snap_scope();
        print_allocations_of_an_instance();
        bench_walks(criterion);
        bench_hit_tests(criterion);
        bench_new_sizes(criterion);
    });
    runtime.block_on(task_context::with_context(context, layout));
}

fn print_allocations_of_an_instance() {
    let (mut launcher, _) = launcher();
    // A warm list and map of children allocate nothing for one more.
    let _: ControlId = launcher.children.insert_at(1.into(), 1, instance());
    launcher.children.take(1.into());
    let (allocations, _) = allocations_of(|| launcher.children.insert_at(1.into(), 1, instance()));
    println!("creating an instance: {allocations} allocations");
}

fn bench_walks(criterion: &mut Criterion) {
    let desktop = Desktop::new(beside_each_other);
    let key = pressed_key();
    let mut group = criterion.benchmark_group("walk");
    group.measurement_time(MEASUREMENT);
    for (name, view) in desktop.views() {
        group.bench_function(format!("find the control of a view: {name}"), |bencher| {
            bencher.iter(|| desktop.root.find_control(black_box(view)));
        });
        group.bench_function(format!("offer a key to a view: {name}"), |bencher| {
            bencher.iter(|| {
                let order = KeyOrder::OutermostFirst;
                desktop
                    .root
                    .offer_key_input(black_box(view), &key, order, &())
            });
        });
    }
    group.finish();
}

fn bench_hit_tests(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("hit test");
    group.measurement_time(MEASUREMENT);

    let desktop = Desktop::new(beside_each_other);
    for (name, view) in desktop.views() {
        let ray = ray_through(view);
        let hit = desktop.root.hit_test(&ray, None);
        assert_eq!(hit.map(|(control, _)| control), Some(view));
        group.bench_function(name, |bencher| {
            bencher.iter(|| desktop.root.hit_test(black_box(&ray), None));
        });
        group.bench_function(format!("{name}, captured"), |bencher| {
            bencher.iter(|| desktop.root.hit_test(black_box(&ray), Some(view)));
        });
    }

    // A hit test looks at the controls of every desktop in the tree.
    drop(desktop);
    let desktop = Desktop::new(in_one_place);
    let ray = ray_through(desktop.view);
    group.bench_function("the ray meets all controls", |bencher| {
        bencher.iter(|| desktop.root.hit_test(black_box(&ray), None));
    });
    group.finish();
}

fn bench_new_sizes(criterion: &mut Criterion) {
    let mut desktop = Desktop::new(beside_each_other);
    let mut group = criterion.benchmark_group("new sizes");
    group.measurement_time(MEASUREMENT);
    for (name, set_width) in [
        ("all controls", Desktop::set_width_of_all as fn(&mut _, _)),
        ("one view", Desktop::set_width_of_one_view),
    ] {
        for (timed, time_of) in [
            (
                "run and walk",
                (|times| times.run_and_walk) as fn(LayoutTimes) -> _,
            ),
            ("walk", |times| times.walk),
        ] {
            group.bench_function(format!("{name}: {timed}"), |bencher| {
                bencher.iter_custom(|iterations| {
                    (0..iterations)
                        .map(|iteration| {
                            // Every other run gives the old size back, so each one has work to do.
                            set_width(&mut desktop, SLOT - (iteration % 2) as u32);
                            time_of(desktop.lay_out())
                        })
                        .sum()
                });
            });
        }
    }
    group.finish();
}

struct Desktop {
    root: Control<ProjectParts, BenchDomain>,
    /// The view of the first launcher in the root project.
    view: ControlId,
    /// The view inside the nested projects.
    nested_view: ControlId,
    resizes: Resizes,
}

impl Desktop {
    /// Creates a desktop whose root project has the slot with an index at `position_of` it.
    fn new(position_of: fn(u32) -> SlotPosition) -> Self {
        let mut root = project();
        let views: Vec<_> = (0..LAUNCHER_COUNT)
            .map(|index| {
                let (launcher, view) = launcher();
                insert_slot(&mut root, position_of(index), launcher);
                view
            })
            .collect();
        let (launcher, nested_view) = launcher();
        let mut nested = project();
        insert_slot(&mut nested, SlotPosition::new(0, 0), launcher);
        for _ in 1..NESTED_PROJECT_COUNT {
            let mut outer = project();
            insert_slot(&mut outer, SlotPosition::new(0, 0), nested);
            nested = outer;
        }
        insert_slot(&mut root, position_of(LAUNCHER_COUNT), nested);
        root.layout_item_mut()
            .anchor_to(LocationSpace::World, Anchoring::default());

        let mut desktop = Self {
            root,
            view: views[0],
            nested_view,
            resizes: Resizes::default(),
        };
        desktop.lay_out();
        desktop
    }

    /// Returns the views that the walks and hit tests are measured with, and their names.
    fn views(&self) -> [(&'static str, ControlId); 2] {
        [("flat", self.view), ("nested", self.nested_view)]
    }

    /// Changes the width of the launchers in the root project, and of all that is inside them.
    fn set_width_of_all(&mut self, width: u32) {
        for launcher in self.root.children.iter_mut() {
            let Some(launcher) = launcher.get_mut::<LauncherParts>() else {
                continue;
            };
            launcher.content.face.set_width(width);
            let instance = launcher.children[0.into()].get_mut::<InstanceParts>();
            let instance = instance.expect("a launcher holds instances");
            instance.content.title_bar.set_width(width);
            view_of(instance).set_width(width);
        }
    }

    /// Changes the width of the view of the first launcher.
    ///
    /// The view keeps the width of the other views at most, so that nothing else gets a new size.
    fn set_width_of_one_view(&mut self, width: u32) {
        let launcher = self.root.children[0.into()].get_mut::<LauncherParts>();
        let launcher = launcher.expect("the first slot is a launcher");
        let instance = launcher.children[0.into()].get_mut::<InstanceParts>();
        view_of(instance.expect("a launcher holds instances")).set_width(width);
    }

    /// Runs layout and the size walk.
    fn lay_out(&mut self) -> LayoutTimes {
        // Nothing takes the changes that a layout run queues, so they would pile up.
        drop(task_context::take_changes::<SceneChange>().release());
        let mut walk = Duration::ZERO;
        let run_started = Instant::now();
        current_layout::lay_out(&mut self.resizes, |resizes| {
            let walk_started = Instant::now();
            self.root.apply_layout(resizes);
            walk = walk_started.elapsed();
        });
        LayoutTimes {
            run_and_walk: run_started.elapsed(),
            walk,
        }
    }
}

struct LayoutTimes {
    run_and_walk: Duration,
    walk: Duration,
}

#[derive(Debug)]
struct BenchDomain;

impl ControlDomain for BenchDomain {
    type Command = ();
    type KeyFacts = ();
    type ZoomLevel = ();
}

#[derive(Debug)]
struct ProjectParts;

impl ControlBehavior<BenchDomain> for ProjectParts {
    type ChildLayouter = Matrix;
}

#[derive(Debug)]
struct LauncherParts {
    face: Plate,
}

impl ControlBehavior<BenchDomain> for LauncherParts {
    /// The input of an instance is its position on the visor.
    type ChildLayouter = Visor<usize>;
}

impl LauncherParts {
    fn face(&mut self) -> &mut dyn ControlPart {
        &mut self.face
    }
}

#[derive(Debug)]
struct InstanceParts {
    title_bar: Plate,
}

impl ControlBehavior<BenchDomain> for InstanceParts {
    type ChildLayouter = SingleChild;
}

impl InstanceParts {
    fn title_bar(&mut self) -> &mut dyn ControlPart {
        &mut self.title_bar
    }
}

#[derive(Debug)]
struct ViewParts {
    plate: Plate,
}

impl ControlBehavior<BenchDomain> for ViewParts {
    type ChildLayouter = NoChildren;
}

impl ViewParts {
    fn plate(&mut self) -> &mut dyn ControlPart {
        &mut self.plate
    }
}

/// A part that keeps the size it gets, and shows nothing.
#[derive(Debug)]
struct Plate {
    item: Leaf,
    height: u32,
    size: Size3,
}

impl Plate {
    fn new(height: u32) -> Self {
        Self {
            item: Leaf::new(LayoutSize::from([SLOT, height, 0])),
            height,
            size: Size3::default(),
        }
    }

    fn set_width(&mut self, width: u32) {
        self.item
            .set_measured(LayoutSize::from([width, self.height, 0]));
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
            resize.apply(|size| self.size = size);
        }
    }
}

fn project() -> Control<ProjectParts, BenchDomain> {
    let input = SlotsInput {
        column_count: NonZeroU32::new(20).expect("20 is not zero"),
        slot_extent: SizePx::new(SLOT, SLOT),
    };
    let matrix = Matrix {
        style: MatrixStyle { spacing: [10, 10] },
    };
    let layout = ControlLayout::only(ControlLayoutMember::children(matrix));
    assemble_control(ProjectParts, input, layout)
}

fn insert_slot<C: ControlBehavior<BenchDomain>>(
    project: &mut Control<ProjectParts, BenchDomain>,
    position: SlotPosition,
    content: Control<C, BenchDomain>,
) {
    let slot = SlotInput {
        position,
        scale: SlotScale::Unscaled,
    };
    let end = project.children.len();
    project.children.insert_at(end.into(), slot, content);
}

/// Creates a launcher with one instance. Returns the id of the instance's view, too.
fn launcher() -> (Control<LauncherParts, BenchDomain>, ControlId) {
    let parts = LauncherParts {
        face: Plate::new(SLOT),
    };
    let input = VisorInput {
        center: Some(0),
        is_expanded: false,
    };
    let style = VisorStyle {
        max_arc_radians: 1.0,
        arc_softness_child_count: 4.0,
    };
    let members = [
        (
            ControlLayoutMember::part(LauncherParts::face),
            LayerRole::Primary,
        ),
        (
            ControlLayoutMember::children(Visor::new(style)),
            LayerRole::Other,
        ),
    ];
    let layout = ControlLayout::arranged(Layered::new(LayerSizing::PrimaryChild), members);
    let mut launcher = assemble_control(parts, input, layout);
    let instance = instance();
    let view = instance.children[0.into()].id();
    launcher.children.insert_at(0.into(), 0, instance);
    (launcher, view)
}

/// Creates an instance with a title bar above its view.
fn instance() -> Control<InstanceParts, BenchDomain> {
    const TITLE_BAR_HEIGHT: u32 = SLOT / 5;

    let parts = InstanceParts {
        title_bar: Plate::new(TITLE_BAR_HEIGHT),
    };
    let members = [
        ControlLayoutMember::part(InstanceParts::title_bar),
        ControlLayoutMember::children(SingleChild),
    ];
    let layout = ControlLayout::stacked(VStack::default(), members);
    let mut instance = assemble_control(parts, (), layout);
    let view = ViewParts {
        plate: Plate::new(SLOT - TITLE_BAR_HEIGHT),
    };
    let layout = ControlLayout::only(ControlLayoutMember::part(ViewParts::plate));
    let view = assemble_control(view, (), layout);
    instance.children.insert_at(0.into(), (), view);
    instance
}

fn view_of(instance: &mut Control<InstanceParts, BenchDomain>) -> &mut Plate {
    let view = instance.children[0.into()].get_mut::<ViewParts>();
    &mut view.expect("an instance holds a view").content.plate
}

fn beside_each_other(index: u32) -> SlotPosition {
    SlotPosition::new(index % 20, index / 20)
}

fn in_one_place(_index: u32) -> SlotPosition {
    SlotPosition::new(0, 0)
}

fn pressed_key() -> KeyInput {
    let event = ViewEvent::KeyboardInput {
        device_id: DeviceId::dummy(),
        event: KeyEvent {
            physical_key: PhysicalKey::Code(KeyCode::KeyA),
            logical_key: Key::Character("a".into()),
            text: None,
            location: KeyLocation::Standard,
            state: ElementState::Pressed,
            repeat: false,
            key_without_modifiers: None,
        },
        is_synthetic: false,
    };
    KeyInput::from_view_event(&event, ModifiersState::empty()).expect("it is a key event")
}

/// Returns the ray that meets the middle of `control`.
fn ray_through(control: ControlId) -> CameraRay {
    let window_size = SizePx::new(1000, 700);
    let item = control.layout_item().target_box();
    let middle = item
        .expect("a layout run placed it")
        .bounds
        .transform
        .translate;
    // The camera shows one unit as one pixel, and the origin of the world in the middle of the
    // window.
    let point = Point::new(500.0 + middle.x, 350.0 + middle.y);
    RenderGeometry::new(window_size, PixelCamera::default())
        .camera_ray(point)
        .expect("the window is not empty")
}

criterion_group!(control_tree, bench);
criterion_main!(control_tree);
