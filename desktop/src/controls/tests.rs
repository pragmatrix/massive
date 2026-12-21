//! Tests of the arrangement tree through the handles controls use (ADR 0052, Phase 3).

mod counting_allocator;

use std::cell::Cell;
use std::panic::{self, AssertUnwindSafe};

use massive_animation::AnimationMode;
use massive_applications::begin_frame;
use massive_applications::task_context;
use massive_geometry::{Size3, Transform, Vector3};
use massive_layout::{
    ArrangementRule, ChildIndex, ChildPlacement, LayoutScratch, Layouter, MeasuredLayout, Offset,
    Placement, Rect, Size,
};
use massive_scene::{
    Change, Id, Location, LocationParent, LocationSpace, SceneChange, TransitionKind,
};
use slotmap::Key;

use super::current_layout::test_task::{with_layout_task, with_layout_task_collecting};
use super::current_layout::{check_taken, lay_out, needs_layout};
use super::{Anchoring, Arrangement, Control, Entry, LayoutItem, LayoutItemRef, Leaf};
use counting_allocator::allocations_of;

#[tokio::test]
async fn a_run_lays_out_only_what_its_changes_reach_and_stops_at_an_unchanged_size() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut middle = Arrangement::new(Probe::fixed([100, 100, 0]));
        let mut inner = leaf(10);
        let mut sibling = leaf(20);
        middle.insert_at(0.into(), &mut inner, 0);
        root.insert_at(0.into(), &mut middle, 0);
        root.insert_at(1.into(), &mut sibling, 200);
        lay_out_animating();
        let root_calls = calls_of(&root);
        let middle_calls = calls_of(&middle);

        inner.set_measured(Size([30, 10, 0]));
        let changes = lay_out_animating();

        assert!(inner.take_resize().is_some());
        assert_eq!(calls_of(&middle), (middle_calls.0 + 1, middle_calls.1 + 1));
        assert_eq!(
            calls_of(&root),
            root_calls,
            "the run stopped below the root"
        );
        for untouched in [root.location(), middle.location(), sibling.location()] {
            assert!(!changes.iter().any(|change| names(change, untouched)));
        }
    })
    .await;
}

#[tokio::test]
async fn a_move_only_run_changes_one_location_and_resizes_nothing() {
    with_layout_task(async {
        let mut root = root(Probe::fixed([1000, 100, 0]));
        let mut moved = leaf(10);
        let mut kept = leaf(10);
        root.insert_at(0.into(), &mut moved, 0);
        root.insert_at(1.into(), &mut kept, 100);
        lay_out_animating();
        for item in [&mut *root, &mut *moved, &mut *kept] {
            let _first_size = item.take_resize();
        }

        root.set_child_input(&moved, 50);
        let frame = begin_frame();
        let resized = lay_out();
        let changes = frame.submission::<SceneChange>().into_parts().0.release();

        assert!(!resized);
        assert_eq!(changes.len(), 1);
        assert_eq!(
            transitions_to(&changes, moved.location()),
            [(translation(50), Kind::Animate)]
        );
        for item in [&mut *root, &mut *moved, &mut *kept] {
            assert!(item.take_resize().is_none());
        }
        assert!(!root.resized_below());
    })
    .await;
}

#[tokio::test]
async fn an_entry_from_creates_the_location_at_its_origin_and_animates_it_in() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        lay_out_animating();
        let mut entering = leaf(10);
        entering.set_entry(Entry::From(Box::new(translation(-500))));
        root.insert_at(0.into(), &mut entering, 40);

        let changes = lay_out_animating();

        let created = created_location(&changes, entering.location()).expect("is created");
        assert_eq!(
            transform_value(&changes, created.transform),
            Some(translation(-500))
        );
        assert_eq!(
            transitions_to(&changes, entering.location()),
            [(translation(40), Kind::Animate)]
        );
    })
    .await;
}

#[tokio::test]
async fn an_entry_from_animates_in_a_location_an_earlier_run_created_hidden() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut entering = leaf(10);
        lay_out_animating();
        entering.set_entry(Entry::From(Box::new(translation(-500))));
        root.insert_at(0.into(), &mut entering, 40);

        let changes = lay_out_animating();

        assert!(created_location(&changes, entering.location()).is_none());
        let shown = updated_location(&changes, entering.location()).expect("is updated");
        assert_eq!(shown.parent, LocationParent::Location(root.location()));
        assert_eq!(shown.alpha(), 1.0);
        assert_eq!(
            transform_value(&changes, shown.transform),
            Some(translation(-500))
        );
        assert_eq!(
            transitions_to(&changes, entering.location()),
            [(translation(40), Kind::Animate)]
        );
    })
    .await;
}

#[tokio::test]
async fn an_entry_following_follows_a_leader_added_in_the_same_transaction() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        lay_out_animating();
        let mut follower = Arrangement::new(Probe::extent());
        let mut leader = leaf(10);
        follower.set_entry(Entry::Following(leader.to_ref()));
        follower.insert_at(0.into(), &mut leader, 0);
        root.insert_at(0.into(), &mut follower, 0);

        let changes = lay_out_animating();

        let leader_created = changes
            .iter()
            .position(|change| created(change, leader.location()))
            .expect("the leader is created");
        let follow = changes
            .iter()
            .position(|change| {
                transition(change, follower.location()).is_some_and(|(_, kind)| {
                    kind == TransitionKind::Follow {
                        leader: leader.location(),
                    }
                })
            })
            .expect("the follower follows its leader");
        assert!(leader_created < follow);
    })
    .await;
}

#[tokio::test]
async fn an_entry_following_a_dropped_leader_enters_at_once() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        lay_out_animating();
        let mut follower = leaf(10);
        follower.set_entry(Entry::Following(leaf(10).to_ref()));
        root.insert_at(0.into(), &mut follower, 0);

        let changes = lay_out_animating();

        assert!(created_location(&changes, follower.location()).is_some());
        assert!(transitions_to(&changes, follower.location()).is_empty());
    })
    .await;
}

#[tokio::test]
async fn an_entry_following_a_leader_not_below_its_follower_enters_at_once() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut follower = leaf(10);
        let mut sibling = leaf(10);
        follower.set_entry(Entry::Following(sibling.to_ref()));
        root.insert_at(0.into(), &mut follower, 0);
        root.insert_at(1.into(), &mut sibling, 20);

        let changes = lay_out_animating();

        assert!(created_location(&changes, follower.location()).is_some());
        assert!(transitions_to(&changes, follower.location()).is_empty());
    })
    .await;
}

#[tokio::test]
async fn an_item_shown_again_whose_leader_moved_out_from_below_it_enters_at_once() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut follower = Arrangement::new(Probe::extent());
        let mut leader = leaf(10);
        follower.set_entry(Entry::Following(leader.to_ref()));
        follower.insert_at(0.into(), &mut leader, 0);
        root.insert_at(0.into(), &mut follower, 0);
        lay_out_animating();
        follower.detach();
        lay_out_animating();

        root.insert_at(0.into(), &mut leader, 20);
        root.insert_at(0.into(), &mut follower, 0);
        let changes = lay_out_animating();

        let shown = updated_location(&changes, follower.location()).expect("is shown again");
        assert_eq!(shown.parent, LocationParent::Location(root.location()));
        assert!(transitions_to(&changes, follower.location()).is_empty());
    })
    .await;
}

#[tokio::test]
async fn a_setter_snaps_until_a_run_shows_the_item() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut item = leaf(10);
        root.insert_at(0.into(), &mut item, 0);

        assert_eq!(item.animation_mode(), AnimationMode::Snap);
        lay_out_animating();
        assert_eq!(item.animation_mode(), AnimationMode::Animate);
    })
    .await;
}

#[tokio::test]
async fn every_item_of_a_run_takes_the_transactions_mode() {
    with_layout_task(async {
        let mut root = root(Probe::fixed([1000, 100, 0]));
        let mut first = leaf(10);
        let mut second = leaf(10);
        root.insert_at(0.into(), &mut first, 0);
        root.insert_at(1.into(), &mut second, 100);
        lay_out_animating();

        root.set_child_input(&first, 10);
        root.set_child_input(&second, 110);
        let snapped = {
            let _snap = task_context::snap_scope();
            lay_out();
            take_scene_changes()
        };
        root.set_child_input(&first, 20);
        root.set_child_input(&second, 120);
        let animated = lay_out_animating();

        // A snapped move writes only the transform, which names no location.
        let transform_updates = snapped
            .iter()
            .filter(|change| matches!(change, SceneChange::Transform(Change::Update(..))))
            .count();
        assert_eq!(transform_updates, 2);
        assert!(
            !snapped
                .iter()
                .any(|change| matches!(change, SceneChange::LocationTransition(_)))
        );
        for item in [&first, &second] {
            assert_eq!(
                transitions_to(&animated, item.location())[0].1,
                Kind::Animate
            );
        }
    })
    .await;
}

#[tokio::test]
async fn a_first_resize_snaps_and_a_later_one_animates() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut item = leaf(10);
        root.insert_at(0.into(), &mut item, 0);
        lay_out_animating();
        let first = item
            .take_resize()
            .expect("the first size")
            .apply(|_| current_mode());

        item.set_measured(Size([20, 10, 0]));
        lay_out_animating();
        let later = item
            .take_resize()
            .expect("a later size")
            .apply(|_| current_mode());

        assert_eq!(
            (first, later),
            (AnimationMode::Snap, AnimationMode::Animate)
        );
    })
    .await;
}

#[tokio::test]
async fn a_first_size_snaps_its_own_control_while_a_child_controls_later_resize_animates() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut child = SizeRecorder::new(leaf(10));
        root.insert_at(0.into(), &mut child.item, 0);
        lay_out_animating();
        child.apply_layout();

        let mut panel = Panel {
            item: Arrangement::new(Probe::extent()),
            applied_in: None,
            child,
        };
        panel.item.insert_at(0.into(), &mut panel.child.item, 0);
        panel.child.item.set_measured(Size([20, 10, 0]));
        root.insert_at(0.into(), &mut panel.item, 0);
        lay_out_animating();
        panel.apply_layout();

        assert_eq!(panel.applied_in, Some(AnimationMode::Snap));
        assert_eq!(panel.child.applied_in, Some(AnimationMode::Animate));
    })
    .await;
}

#[tokio::test]
async fn child_inputs_stay_in_line_when_a_child_drops_itself() {
    with_layout_task(async {
        let (root, children) = root_with_children_at([1, 2, 3]);
        let [_first, dropped, _last] = children;

        drop(dropped);

        assert_eq!(inputs_and_widths(&root), (vec![1, 3], vec![1, 3]));
    })
    .await;
}

#[tokio::test]
async fn child_inputs_stay_in_line_with_set_child_input() {
    with_layout_task(async {
        let (mut root, children) = root_with_children_at([1, 2, 3]);

        root.set_child_input(&children[1], 7);

        assert_eq!(inputs_and_widths(&root), (vec![1, 7, 3], vec![1, 2, 3]));
    })
    .await;
}

#[tokio::test]
async fn child_inputs_stay_in_line_with_a_reorder_within_one_arrangement() {
    with_layout_task(async {
        let (mut root, mut children) = root_with_children_at([1, 2, 3]);

        root.insert_at(0.into(), &mut children[2], 3);

        assert_eq!(inputs_and_widths(&root), (vec![3, 1, 2], vec![3, 1, 2]));
    })
    .await;
}

#[tokio::test]
#[should_panic(expected = "would close a cycle")]
async fn insert_at_panics_when_it_would_close_a_cycle() {
    with_layout_task(async {
        let mut outer = Arrangement::new(Probe::extent());
        let mut inner = Arrangement::new(Probe::extent());
        outer.insert_at(0.into(), &mut inner, 0);

        inner.insert_at(0.into(), &mut outer, 0);
    })
    .await;
}

#[tokio::test]
async fn a_stale_layout_item_ref_whose_record_another_item_reuses_returns_none() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut dropped = leaf(10);
        root.insert_at(0.into(), &mut dropped, 0);
        lay_out_animating();
        let stale = dropped.to_ref();
        assert!(stale.settled().is_some());

        drop(dropped);
        let mut reusing = leaf(10);
        root.insert_at(0.into(), &mut reusing, 0);
        lay_out_animating();

        assert_eq!(slot_of(reusing.to_ref()), slot_of(stale));
        assert!(reusing.to_ref().settled().is_some());
        assert_eq!(stale.settled(), None);
    })
    .await;
}

#[tokio::test]
async fn a_dropped_parent_detaches_and_hides_what_hangs_from_it() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut parent = Arrangement::new(Probe::extent());
        let mut child = leaf(10);
        parent.insert_at(0.into(), &mut child, 0);
        root.insert_at(0.into(), &mut parent, 0);
        lay_out_animating();
        assert!(
            child
                .to_ref()
                .settled()
                .is_some_and(|settled| settled.visible)
        );

        drop(parent);
        assert!(needs_layout());
        let changes = lay_out_animating();

        let hidden = updated_location(&changes, child.location()).expect("is moved");
        assert_eq!(hidden.parent, LocationParent::Root(LocationSpace::World));
        assert_eq!(hidden.alpha(), 0.0);
        assert!(transitions_to(&changes, child.location()).is_empty());
        assert_eq!(child.to_ref().settled(), None);
        assert_eq!(child.animation_mode(), AnimationMode::Snap);
    })
    .await;
}

#[tokio::test]
async fn nothing_below_a_detached_item_is_placed_or_resized_until_it_is_attached_again() {
    with_layout_task(async {
        let mut root = root(Probe::fixed([1000, 100, 0]));
        let mut panel = Arrangement::new(Probe::extent());
        let mut title = Arrangement::new(Probe::fixed([100, 10, 0]));
        let mut text = leaf(10);
        title.insert_at(0.into(), &mut text, 0);
        panel.insert_at(0.into(), &mut title, 0);
        root.insert_at(0.into(), &mut panel, 0);
        lay_out_animating();
        let _first_size = text.take_resize();
        panel.detach();
        lay_out_animating();

        text.set_measured(Size([20, 10, 0]));
        let frame = begin_frame();
        let resized = lay_out();
        let changes = frame.submission::<SceneChange>().into_parts().0.release();

        assert!(!resized);
        assert!(text.take_resize().is_none());
        assert!(!changes.iter().any(|change| names(change, text.location())));
        root.insert_at(0.into(), &mut panel, 0);
        lay_out_animating();
        assert!(text.take_resize().is_some());
    })
    .await;
}

#[tokio::test]
async fn an_item_attached_again_at_its_last_size_reports_no_resize() {
    with_layout_task(async {
        let mut root = root(Probe::fixed([1000, 100, 0]));
        let mut item = leaf(10);
        root.insert_at(0.into(), &mut item, 0);
        lay_out_animating();
        let _first_size = item.take_resize();
        item.detach();
        lay_out_animating();

        root.insert_at(0.into(), &mut item, 0);
        let frame = begin_frame();
        let resized = lay_out();
        frame.submission::<SceneChange>().into_parts().0.release();

        assert!(!resized);
        assert!(item.take_resize().is_none());
        assert!(!root.resized_below());
        assert_eq!(item.animation_mode(), AnimationMode::Animate);
    })
    .await;
}

#[tokio::test]
async fn an_item_attached_again_at_a_new_size_snaps_to_it() {
    with_layout_task(async {
        let mut root = root(Probe::fixed([1000, 100, 0]));
        let mut item = leaf(10);
        root.insert_at(0.into(), &mut item, 0);
        lay_out_animating();
        let _first_size = item.take_resize();
        item.detach();
        lay_out_animating();

        item.set_measured(Size([20, 10, 0]));
        root.insert_at(0.into(), &mut item, 0);
        lay_out_animating();
        let applied_in = item
            .take_resize()
            .expect("the new size")
            .apply(|_| current_mode());

        assert_eq!(applied_in, AnimationMode::Snap);
    })
    .await;
}

#[tokio::test]
async fn an_entry_applies_again_when_a_detached_item_is_attached_again() {
    with_layout_task(async {
        let mut root = root(Probe::fixed([1000, 100, 0]));
        let mut item = leaf(10);
        item.set_entry(Entry::From(Box::new(translation(-500))));
        root.insert_at(0.into(), &mut item, 40);
        lay_out_animating();
        item.detach();
        lay_out_animating();

        root.insert_at(0.into(), &mut item, 40);
        let changes = lay_out_animating();

        assert_eq!(
            transitions_to(&changes, item.location()),
            [(translation(40), Kind::Animate)]
        );
    })
    .await;
}

#[tokio::test]
async fn a_descendant_of_an_item_attached_again_enters_again_and_snaps_to_its_first_size() {
    with_layout_task(async {
        let mut root = root(Probe::fixed([1000, 100, 0]));
        let mut panel = Arrangement::new(Probe::extent());
        let mut item = leaf(10);
        item.set_entry(Entry::From(Box::new(translation(-500))));
        panel.insert_at(0.into(), &mut item, 40);
        root.insert_at(0.into(), &mut panel, 0);
        let first_changes = lay_out_animating();
        let transform = created_location(&first_changes, item.location())
            .expect("is created")
            .transform;
        let _first_size = item.take_resize();
        panel.detach();
        lay_out_animating();

        item.set_measured(Size([20, 10, 0]));
        root.insert_at(0.into(), &mut panel, 0);
        let changes = lay_out_animating();
        let applied_in = item
            .take_resize()
            .expect("the new size")
            .apply(|_| current_mode());

        assert_eq!(
            transform_value(&changes, transform),
            Some(translation(-500))
        );
        assert_eq!(
            transitions_to(&changes, item.location()),
            [(translation(40), Kind::Animate)]
        );
        assert_eq!(applied_in, AnimationMode::Snap);
    })
    .await;
}

#[tokio::test]
async fn a_change_below_an_unchanged_arrangement_is_placed_when_its_detached_ancestor_returns() {
    with_layout_task(async {
        let mut root = root(Probe::fixed([1000, 100, 0]));
        let mut panel = Arrangement::new(Probe::extent());
        let mut body = Arrangement::new(Probe::extent());
        let mut title = Arrangement::new(Probe::fixed([100, 10, 0]));
        let mut text = leaf(10);
        title.insert_at(0.into(), &mut text, 0);
        body.insert_at(0.into(), &mut title, 0);
        panel.insert_at(0.into(), &mut body, 0);
        root.insert_at(0.into(), &mut panel, 0);
        lay_out_animating();
        let _first_size = text.take_resize();
        panel.detach();
        lay_out_animating();
        text.set_measured(Size([20, 10, 0]));
        lay_out_animating();

        root.insert_at(0.into(), &mut panel, 0);
        lay_out_animating();

        assert!(text.take_resize().is_some());
    })
    .await;
}

#[tokio::test]
async fn an_item_moved_into_an_arrangement_that_no_run_places_is_hidden() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut unplaced = Arrangement::new(Probe::extent());
        let mut item = leaf(10);
        root.insert_at(0.into(), &mut item, 0);
        lay_out_animating();

        unplaced.insert_at(0.into(), &mut item, 0);
        let changes = lay_out_animating();

        let hidden = updated_location(&changes, item.location()).expect("is moved");
        assert_eq!(hidden.parent, LocationParent::Root(LocationSpace::World));
        assert_eq!(hidden.alpha(), 0.0);
    })
    .await;
}

#[tokio::test]
async fn dropping_an_arrangement_and_then_its_children_after_a_run_leaves_no_layout_work() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut child = leaf(10);
        root.insert_at(0.into(), &mut child, 0);
        lay_out_animating();

        drop(root);
        drop(child);

        assert!(!needs_layout());
    })
    .await;
}

#[tokio::test]
async fn read_returns_none_until_a_run_measures_a_new_child_arrangement() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        lay_out_animating();
        let mut child = Arrangement::new(Probe::extent());
        root.insert_at(0.into(), &mut child, 0);

        let before_run = root.read(|_, children| children.len());
        lay_out_animating();
        let after_run = root.read(|_, children| children.len());

        assert_eq!((before_run, after_run), (None, Some(1)));
    })
    .await;
}

#[tokio::test]
async fn an_item_moved_out_from_below_a_hidden_arrangement_enters() {
    with_layout_task(async {
        let mut root = root(Probe::fixed([1000, 100, 0]));
        let mut panel = Arrangement::new(Probe::extent());
        let mut item = leaf(10);
        item.set_entry(Entry::From(Box::new(translation(-500))));
        panel.insert_at(0.into(), &mut item, 40);
        root.insert_at(0.into(), &mut panel, 0);
        let first_changes = lay_out_animating();
        let transform = created_location(&first_changes, item.location())
            .expect("is created")
            .transform;
        panel.detach();
        lay_out_animating();

        root.insert_at(0.into(), &mut item, 40);
        let changes = lay_out_animating();

        assert_eq!(
            transform_value(&changes, transform),
            Some(translation(-500))
        );
    })
    .await;
}

#[tokio::test]
#[should_panic(
    expected = "a closure passed to `Arrangement::update` or `Arrangement::read` \
                           touched, created, or dropped a layout item"
)]
async fn arrangement_update_panics_naming_the_cause_when_its_closure_touches_a_layout_item() {
    with_layout_task(async {
        let mut arrangement = Arrangement::new(Probe::extent());
        let mut item = leaf(10);

        arrangement.update(|_| item.set_measured(Size([20, 10, 0])));
    })
    .await;
}

#[tokio::test]
#[should_panic(
    expected = "a closure passed to `Arrangement::update` or `Arrangement::read` \
                           touched, created, or dropped a layout item"
)]
async fn arrangement_update_panics_naming_the_cause_when_its_closure_drops_a_layout_item() {
    with_layout_task(async {
        let mut arrangement = Arrangement::new(Probe::extent());
        let mut item = leaf(10);
        arrangement.insert_at(0.into(), &mut item, 0);

        arrangement.update(move |_| drop(item));
    })
    .await;
}

#[tokio::test]
async fn a_handle_dropped_after_its_tree_does_nothing() {
    let item = with_layout_task(async { leaf(10) }).await;

    drop(item);
}

#[tokio::test]
async fn a_handle_dropped_while_a_panic_unwinds_does_nothing() {
    with_layout_task(async {
        let mut arrangement = Arrangement::new(Probe::extent());
        let mut item = leaf(10);
        arrangement.insert_at(0.into(), &mut item, 0);

        // The item drops while the panic unwinds, so its drop must leave the tree alone.
        let unwound = panic::catch_unwind(AssertUnwindSafe(move || {
            let _dropped_while_unwinding = item;
            panic!("the control failed");
        }));

        assert!(unwound.is_err());
        assert_eq!(arrangement.len(), 1);
    })
    .await;
}

#[tokio::test]
async fn a_move_only_run_and_a_resize_run_allocate_nothing_once_warm() {
    with_layout_task_collecting::<DroppedChange, _>(async {
        let mut root = root(Probe::fixed([1000, 100, 0]));
        let mut moved = leaf(10);
        let mut resized = leaf(10);
        root.insert_at(0.into(), &mut moved, 0);
        root.insert_at(1.into(), &mut resized, 100);
        lay_out_dropping_changes();

        let mut runs = [0; 4];
        for (round, allocations) in runs.iter_mut().enumerate() {
            let step = round as u32 + 1;
            match round % 2 {
                0 => root.set_child_input(&moved, step as i32),
                _ => resized.set_measured(Size([10 + step, 10, 0])),
            }
            let frame = begin_frame();
            *allocations = allocations_of(lay_out).0;
            frame.submission::<DroppedChange>().into_parts().0.release();
        }

        // The first two runs warm the buffers of a move and a resize, so only the last two count.
        assert_eq!(runs[2..], [0, 0]);
    })
    .await;
}

#[tokio::test]
async fn an_item_anchored_to_an_item_is_placed_at_its_anchor_point() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut anchor = leaf(10);
        let mut anchored = leaf(20);
        root.insert_at(0.into(), &mut anchor, 0);
        anchored.anchor_to(anchor.to_ref(), pinned(Vector3::X, Vector3::ZERO));

        let changes = lay_out_animating();

        let created = created_location(&changes, anchored.location()).expect("is created");
        assert_eq!(created.parent, LocationParent::Location(anchor.location()));
        assert_eq!(
            transform_value(&changes, created.transform),
            Some(translation(10))
        );
    })
    .await;
}

#[tokio::test]
async fn an_item_anchored_to_an_item_is_placed_again_when_its_anchor_resizes() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut anchor = leaf(10);
        let mut anchored = leaf(20);
        root.insert_at(0.into(), &mut anchor, 0);
        anchored.anchor_to(anchor.to_ref(), pinned(Vector3::X, Vector3::ZERO));
        lay_out_animating();

        anchor.set_measured(Size([30, 10, 0]));
        let changes = lay_out_animating();

        assert_eq!(
            transitions_to(&changes, anchored.location()),
            [(translation(30), Kind::Animate)]
        );
    })
    .await;
}

#[tokio::test]
async fn an_item_anchored_to_an_item_is_placed_again_when_its_own_size_or_anchoring_changes() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut anchor = leaf(10);
        let mut anchored = leaf(10);
        root.insert_at(0.into(), &mut anchor, 0);
        anchored.anchor_to(anchor.to_ref(), pinned(Vector3::X, Vector3::X));
        lay_out_animating();

        anchored.set_measured(Size([20, 10, 0]));
        let resized_changes = lay_out_animating();
        anchored.anchor_to(anchor.to_ref(), pinned(Vector3::X, Vector3::ZERO));
        let reanchored_changes = lay_out_animating();

        assert_eq!(
            transitions_to(&resized_changes, anchored.location()),
            [(translation(-10), Kind::Animate)]
        );
        assert_eq!(
            transitions_to(&reanchored_changes, anchored.location()),
            [(translation(10), Kind::Animate)]
        );
    })
    .await;
}

#[tokio::test]
async fn an_item_anchored_to_an_item_moves_with_its_anchor_without_a_change_of_its_own() {
    with_layout_task(async {
        let mut root = root(Probe::fixed([1000, 100, 0]));
        let mut anchor = leaf(10);
        let mut anchored = leaf(20);
        root.insert_at(0.into(), &mut anchor, 0);
        anchored.anchor_to(anchor.to_ref(), pinned(Vector3::X, Vector3::ZERO));
        lay_out_animating();

        root.set_child_input(&anchor, 50);
        let changes = lay_out_animating();

        assert_eq!(changes.len(), 1);
        assert_eq!(
            transitions_to(&changes, anchor.location()),
            [(translation(50), Kind::Animate)]
        );
    })
    .await;
}

#[tokio::test]
async fn an_anchor_is_placed_before_the_items_anchored_to_it() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut base = leaf(10);
        let mut anchor = leaf(10);
        let mut anchored = leaf(20);
        root.insert_at(0.into(), &mut base, 0);
        anchored.anchor_to(anchor.to_ref(), pinned(Vector3::X, Vector3::ZERO));
        anchor.anchor_to(base.to_ref(), pinned(Vector3::X, Vector3::ZERO));
        lay_out_animating();

        anchor.set_measured(Size([30, 10, 0]));
        let changes = lay_out_animating();

        assert_eq!(
            transitions_to(&changes, anchored.location()),
            [(translation(30), Kind::Animate)]
        );
    })
    .await;
}

#[tokio::test]
async fn an_item_anchored_to_a_hidden_item_is_hidden_and_enters_with_it() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut panel = Arrangement::new(Probe::extent());
        let mut anchor = leaf(10);
        let mut anchored = leaf(20);
        anchored.set_entry(Entry::From(Box::new(translation(-500))));
        panel.insert_at(0.into(), &mut anchor, 0);
        root.insert_at(0.into(), &mut panel, 0);
        anchored.anchor_to(anchor.to_ref(), pinned(Vector3::X, Vector3::ZERO));
        lay_out_animating();

        panel.detach();
        let hiding_changes = lay_out_animating();

        assert_eq!(anchored.to_ref().settled(), None);
        assert_eq!(anchored.animation_mode(), AnimationMode::Snap);
        assert!(
            !hiding_changes
                .iter()
                .any(|change| names(change, anchored.location()))
        );
        root.insert_at(0.into(), &mut panel, 0);
        let changes = lay_out_animating();
        assert_eq!(
            transitions_to(&changes, anchored.location()),
            [(translation(10), Kind::Animate)]
        );
    })
    .await;
}

#[tokio::test]
async fn a_dropped_anchor_detaches_and_hides_what_is_anchored_to_it() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut anchor = leaf(10);
        let mut anchored = leaf(20);
        root.insert_at(0.into(), &mut anchor, 0);
        anchored.anchor_to(anchor.to_ref(), pinned(Vector3::X, Vector3::ZERO));
        lay_out_animating();

        drop(anchor);
        let changes = lay_out_animating();

        let hidden = updated_location(&changes, anchored.location()).expect("is moved");
        assert_eq!(hidden.parent, LocationParent::Root(LocationSpace::World));
        assert_eq!(hidden.alpha(), 0.0);
        assert_eq!(anchored.to_ref().settled(), None);
    })
    .await;
}

#[tokio::test]
async fn settled_composes_along_an_anchor() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut anchor = leaf(10);
        let mut anchored = leaf(20);
        root.insert_at(0.into(), &mut anchor, 40);
        anchored.anchor_to(anchor.to_ref(), pinned(Vector3::X, Vector3::ZERO));
        lay_out_animating();

        let settled = anchored.to_ref().settled().expect("is placed");

        assert_eq!(settled.bounds.pivoted_at_origin(), translation(50));
        assert_eq!(settled.bounds.size, Size3::from((20.0, 10.0, 0.0)));
        assert_eq!(settled.space, LocationSpace::World);
        assert!(settled.visible);
    })
    .await;
}

#[tokio::test]
async fn an_outposts_resize_reaches_its_owners_size_walk() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut owner = leaf(10);
        let mut outpost = leaf(10);
        root.insert_at(0.into(), &mut owner, 0);
        outpost.anchor_owned(
            LocationSpace::World,
            pinned(Vector3::ZERO, Vector3::ZERO),
            &owner,
        );
        lay_out_animating();

        outpost.set_measured(Size([20, 10, 0]));
        lay_out_animating();

        assert!(owner.resized_below());
        assert!(root.resized_below());
    })
    .await;
}

#[tokio::test]
async fn insert_at_and_anchor_to_return_an_outposts_owner_to_the_default() {
    with_layout_task(async {
        let mut root = root(Probe::fixed([1000, 100, 0]));
        let mut owner = leaf(10);
        let mut parent = Arrangement::new(Probe::fixed([100, 10, 0]));
        let mut anchor = leaf(10);
        let mut outpost = leaf(10);
        root.insert_at(0.into(), &mut owner, 0);
        root.insert_at(1.into(), &mut parent, 100);
        root.insert_at(2.into(), &mut anchor, 200);
        outpost.anchor_to(LocationSpace::World, pinned(Vector3::ZERO, Vector3::ZERO));
        outpost.owned_by(&owner);
        lay_out_animating();

        parent.insert_at(0.into(), &mut outpost, 0);
        outpost.set_measured(Size([20, 10, 0]));
        lay_out_animating();
        let inserted = (parent.resized_below(), owner.resized_below());
        outpost.owned_by(&owner);
        outpost.anchor_to(anchor.to_ref(), pinned(Vector3::X, Vector3::ZERO));
        outpost.set_measured(Size([30, 10, 0]));
        lay_out_animating();
        let anchored = (anchor.resized_below(), owner.resized_below());

        assert_eq!(inserted, (true, false));
        assert_eq!(anchored, (true, false));
    })
    .await;
}

#[tokio::test]
#[should_panic(expected = "A detached layout item has no owner")]
async fn owned_by_panics_on_a_detached_item() {
    with_layout_task(async {
        let mut outpost = leaf(10);
        let owner = leaf(10);

        outpost.owned_by(&owner);
    })
    .await;
}

#[tokio::test]
#[should_panic(expected = "owner was dropped")]
async fn a_resize_that_follows_a_dropped_owner_panics() {
    with_layout_task(async {
        let owner = leaf(10);
        let mut outpost = leaf(10);
        outpost.anchor_owned(
            LocationSpace::World,
            pinned(Vector3::ZERO, Vector3::ZERO),
            &owner,
        );
        lay_out_animating();

        drop(owner);
        outpost.set_measured(Size([20, 10, 0]));
        lay_out_animating();
    })
    .await;
}

#[tokio::test]
#[should_panic(expected = "would close a cycle")]
async fn anchor_to_panics_when_it_would_close_a_cycle() {
    with_layout_task(async {
        let mut outer = Arrangement::new(Probe::extent());
        let mut inner = leaf(10);
        outer.insert_at(0.into(), &mut inner, 0);

        outer.anchor_to(inner.to_ref(), pinned(Vector3::ZERO, Vector3::ZERO));
    })
    .await;
}

#[tokio::test]
#[should_panic(expected = "would close a cycle")]
async fn owned_by_panics_when_it_would_close_a_cycle_of_owners() {
    with_layout_task(async {
        let mut first = leaf(10);
        let mut second = leaf(10);
        first.anchor_to(LocationSpace::World, pinned(Vector3::ZERO, Vector3::ZERO));
        second.anchor_to(LocationSpace::World, pinned(Vector3::ZERO, Vector3::ZERO));
        first.owned_by(&second);

        second.owned_by(&first);
    })
    .await;
}

#[tokio::test]
#[should_panic(expected = "would close a cycle")]
async fn insert_at_panics_when_its_owner_chain_would_close_a_cycle() {
    with_layout_task(async {
        let mut arrangement = Arrangement::new(Probe::extent());
        let mut owner = leaf(10);
        arrangement.anchor_to(LocationSpace::World, pinned(Vector3::ZERO, Vector3::ZERO));
        arrangement.owned_by(&owner);

        arrangement.insert_at(0.into(), &mut owner, 0);
    })
    .await;
}

#[tokio::test]
async fn check_taken_panics_on_a_leaf_resize_that_no_control_took() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut taken = leaf(10);
        let mut untaken = leaf(10);
        root.insert_at(0.into(), &mut taken, 0);
        lay_out_animating();
        let _first_size = taken.take_resize();
        check_taken();

        root.insert_at(1.into(), &mut untaken, 20);
        lay_out_animating();
        let unwound = panic::catch_unwind(check_taken);

        let message = unwound.expect_err("the untaken resize panics");
        let message = message.downcast_ref::<&str>().expect("a literal message");
        assert!(message.contains("did not take the size"));
    })
    .await;
}

#[tokio::test]
#[should_panic(expected = "did not take the size")]
async fn check_taken_covers_every_run_since_the_last_check() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut untaken = leaf(10);
        let mut moved = leaf(10);
        root.insert_at(0.into(), &mut untaken, 0);
        root.insert_at(1.into(), &mut moved, 20);
        lay_out_animating();
        let _first_size = moved.take_resize();

        root.set_child_input(&moved, 30);
        lay_out_animating();

        check_taken();
    })
    .await;
}

/// A rule that places each child at the x offset its input names and counts its calls, so a test
/// sees which arrangements a run measured and placed.
#[derive(Debug, Default)]
struct Probe {
    /// The size it measures whatever its children measure, so a change below it ends there.
    fixed_size: Option<Size<3>>,
    offsets: Vec<i32>,
    measures: Cell<u32>,
    places: Cell<u32>,
}

impl Probe {
    /// Measures the extent of its children at their offsets.
    fn extent() -> Self {
        Self::default()
    }

    /// Measures `size` whatever its children measure.
    fn fixed(size: [u32; 3]) -> Self {
        Self {
            fixed_size: Some(Size(size)),
            ..Self::default()
        }
    }
}

impl Layouter for Probe {
    fn measure(
        &self,
        children: &[MeasuredLayout<3>],
        _scratch: &mut LayoutScratch,
    ) -> MeasuredLayout<3> {
        self.measures.set(self.measures.get() + 1);
        let extent =
            children
                .iter()
                .zip(&self.offsets)
                .fold(Size::EMPTY, |extent, (child, &offset)| {
                    let right = offset.max(0) as u32 + child.size[0];
                    Size([extent[0].max(right), extent[1].max(child.size[1]), 0])
                });
        self.fixed_size.unwrap_or(extent).into()
    }

    fn place(&self, children: ChildPlacement<'_, Transform, 3>, _scratch: &mut LayoutScratch) {
        self.places.set(self.places.get() + 1);
        let placed = children.placements.iter_mut().zip(children.measurements);
        for ((placement, child), &offset) in placed.zip(&self.offsets) {
            let center = Vector3::new(
                f64::from(offset) + f64::from(child.size[0]) * 0.5,
                f64::from(child.size[1]) * 0.5,
                0.0,
            );
            *placement = Placement::new(
                Transform::from_translation(center),
                Rect::new(Offset([offset, 0, 0]), child.size),
            );
        }
    }
}

impl ArrangementRule for Probe {
    type ChildInput = i32;

    fn child_inserted(&mut self, index: ChildIndex, offset: i32) {
        self.offsets.insert(*index, offset);
    }

    fn child_removed(&mut self, index: ChildIndex) {
        self.offsets.remove(*index);
    }
}

/// A leaf control that records the animation mode it applied its last size in.
#[derive(Debug)]
struct SizeRecorder {
    item: Leaf,
    applied_in: Option<AnimationMode>,
}

impl SizeRecorder {
    fn new(item: Leaf) -> Self {
        Self {
            item,
            applied_in: None,
        }
    }
}

impl Control for SizeRecorder {
    fn layout_item(&self) -> &LayoutItem {
        &self.item
    }

    fn apply_layout(&mut self) {
        if let Some(resize) = self.item.take_resize() {
            self.applied_in = Some(resize.apply(|_| current_mode()));
        }
    }
}

/// A composite control that draws at its arrangement's size and holds one child control.
#[derive(Debug)]
struct Panel {
    item: Arrangement<Probe>,
    applied_in: Option<AnimationMode>,
    child: SizeRecorder,
}

impl Control for Panel {
    fn layout_item(&self) -> &LayoutItem {
        &self.item
    }

    fn apply_layout(&mut self) {
        if let Some(resize) = self.item.take_resize() {
            self.applied_in = Some(resize.apply(|_| current_mode()));
        }
        self.child.apply_layout();
    }
}

/// A scene change type that keeps nothing, so a queue of it never allocates.
#[derive(Debug)]
struct DroppedChange;

impl From<SceneChange> for DroppedChange {
    fn from(_change: SceneChange) -> Self {
        Self
    }
}

/// The kind of a location transition, without its timing, which each run allocates anew.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Animate,
    Follow,
}

/// Creates a leaf `width` wide and 10 high.
fn leaf(width: u32) -> Leaf {
    Leaf::new(Size([width, 10, 0]))
}

/// Creates an arrangement anchored to the world's origin, from which a run places its children.
fn root(rule: Probe) -> Arrangement<Probe> {
    let mut root = Arrangement::new(rule);
    root.anchor_to(LocationSpace::World, pinned(Vector3::ZERO, Vector3::ZERO));
    root
}

/// Returns a visible anchoring that pins `item_point` of the item to `anchor_point` of its anchor,
/// both as fractions of their sizes.
fn pinned(anchor_point: Vector3, item_point: Vector3) -> Anchoring {
    Anchoring {
        anchor_point,
        item_point,
        transform: Transform::IDENTITY,
        visible: true,
    }
}

/// Creates a root with leaves whose widths are their offsets, so the rule's inputs and the
/// children's sizes show the same order.
fn root_with_children_at(offsets: [i32; 3]) -> (Arrangement<Probe>, [Leaf; 3]) {
    let mut root = root(Probe::extent());
    let mut children = offsets.map(|offset| leaf(offset as u32));
    for (index, (child, offset)) in children.iter_mut().zip(offsets).enumerate() {
        root.insert_at(index.into(), child, offset);
    }
    (root, children)
}

fn inputs_and_widths(arrangement: &Arrangement<Probe>) -> (Vec<i32>, Vec<i32>) {
    arrangement
        .read(|rule, children| {
            let widths = children.iter().map(|child| child.size[0] as i32).collect();
            (rule.offsets.clone(), widths)
        })
        .expect("Every child is a leaf")
}

/// Returns how often the arrangement's rule measured and placed.
fn calls_of(arrangement: &Arrangement<Probe>) -> (u32, u32) {
    arrangement
        .read(|rule, _| (rule.measures.get(), rule.places.get()))
        .expect("Every child arrangement was measured")
}

/// Returns the slot of the arena that the record of `item` occupies, whatever its version.
fn slot_of(item: LayoutItemRef) -> u32 {
    // A slot map key exposes no slot, so this reads the low half of its FFI form, where slotmap 1.1
    // keeps it.
    item.key().data().as_ffi() as u32
}

/// Runs layout in an animating transaction and returns the scene changes the run sent.
fn lay_out_animating() -> Vec<SceneChange> {
    take_scene_changes();
    let frame = begin_frame();
    lay_out();
    frame.submission::<SceneChange>().into_parts().0.release()
}

/// Runs layout in an animating transaction whose scene changes keep nothing.
fn lay_out_dropping_changes() {
    let frame = begin_frame();
    lay_out();
    frame.submission::<DroppedChange>().into_parts().0.release();
}

/// Takes the scene changes the task queued so far.
fn take_scene_changes() -> Vec<SceneChange> {
    task_context::take_changes::<SceneChange>().release()
}

/// Returns the animation mode a modification queued now would take.
fn current_mode() -> AnimationMode {
    task_context::animation_mode()
}

/// Returns a move along x by `x`.
fn translation(x: i32) -> Transform {
    Transform::from_translation((f64::from(x), 0.0, 0.0))
}

/// Returns the transforms and kinds of the location transitions that `changes` send to
/// `location`, in their order.
fn transitions_to(changes: &[SceneChange], location: Id<Location>) -> Vec<(Transform, Kind)> {
    changes
        .iter()
        .filter_map(|change| transition(change, location))
        .map(|(transform, kind)| {
            let kind = match kind {
                TransitionKind::Animate(_) => Kind::Animate,
                TransitionKind::Follow { .. } => Kind::Follow,
                TransitionKind::AnimateFrom { .. } => panic!("The run never animates from"),
            };
            (transform, kind)
        })
        .collect()
}

/// Returns the transform and kind of `change` when it is a location transition of `location`.
fn transition(change: &SceneChange, location: Id<Location>) -> Option<(Transform, TransitionKind)> {
    match change {
        SceneChange::LocationTransition(transition) if transition.id == location => {
            Some((transition.transform, transition.kind))
        }
        _ => None,
    }
}

/// Returns the value `changes` create `location` with.
fn created_location(changes: &[SceneChange], location: Id<Location>) -> Option<Location> {
    changes.iter().find_map(|change| match change {
        SceneChange::Location(Change::Create(id, value)) if *id == location => Some(*value),
        _ => None,
    })
}

/// Returns the last update `changes` send to `location`.
fn updated_location(changes: &[SceneChange], location: Id<Location>) -> Option<Location> {
    changes.iter().rev().find_map(|change| match change {
        SceneChange::Location(Change::Update(id, value)) if *id == location => Some(*value),
        _ => None,
    })
}

/// Returns the last value `changes` create or update `transform` with.
fn transform_value(changes: &[SceneChange], transform: Id<Transform>) -> Option<Transform> {
    changes.iter().rev().find_map(|change| match change {
        SceneChange::Transform(Change::Create(id, value) | Change::Update(id, value))
            if *id == transform =>
        {
            Some(*value)
        }
        _ => None,
    })
}

/// Returns whether `change` creates `location`.
fn created(change: &SceneChange, location: Id<Location>) -> bool {
    matches!(change, SceneChange::Location(Change::Create(id, _)) if *id == location)
}

/// Returns whether `change` writes `location` or the transform it refers to.
fn names(change: &SceneChange, location: Id<Location>) -> bool {
    match change {
        SceneChange::Location(
            Change::Create(id, _)
            | Change::Update(id, _)
            | Change::Release(id)
            | Change::Discard(id),
        ) => *id == location,
        SceneChange::LocationTransition(transition) => transition.id == location,
        SceneChange::Transform(_) | SceneChange::Visual(_) => false,
    }
}
