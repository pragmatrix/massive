//! Tests of the arrangement tree through the handles controls use (ADR 0052, Phase 3).

mod counting_allocator;

use std::any::Any;
use std::cell::Cell;
use std::fmt;
use std::mem;
use std::panic::{self, AssertUnwindSafe};
use std::time::Duration;

use massive_animation::AnimationMode;
use massive_applications::begin_frame;
use massive_applications::task_context;
use massive_geometry::{
    Bounds3, PixelCamera, Point, Quaternion, Size3, SizePx, Transform, Vector3,
};
use massive_layout::{
    ArrangementRule, ChildIndex, ChildPlacement, LayoutScratch, Layouter, MeasuredLayout, Offset,
    Placement, Rect, Size,
};
use massive_motion::Instant;
use massive_renderer::RenderGeometry;
use massive_scene::{
    Change, Id, Location, LocationParent, LocationSpace, LocationTransition, SceneChange,
    TransitionKind,
};

use super::arrangement_tree::with_tree;
use super::current_layout::test_task::{with_layout_task, with_layout_task_collecting};
use super::current_layout::{hit_test, hit_test_plane, lay_out, needs_layout};
use super::{
    Anchor, Anchoring, Arrangement, Control, Entry, LayoutItem, LayoutItemRef, Leaf, Resize,
    Resizes, exit,
};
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
        let (mut resizes, changes) = lay_out_resizing();

        assert!(resizes.take(&inner).is_some());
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

        root.set_child_input(&moved, 50);
        let (resizes, changes) = lay_out_resizing();

        assert!(resizes.is_empty());
        assert_eq!(changes.len(), 1);
        assert_eq!(
            transitions_of(&changes, moved.location()),
            [(translation(50), Kind::Animate)]
        );
        assert!(!root.resized_below());
    })
    .await;
}

#[tokio::test]
async fn an_entry_from_shows_the_location_at_its_origin_and_animates_it_in() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut entering = leaf(10);
        lay_out_animating();
        entering.set_entry(Entry::From(Box::new(translation(-500))));
        root.insert_at(0.into(), &mut entering, 40);

        let changes = lay_out_animating();

        let shown = shown_at_once(&changes, entering.location()).expect("is shown");
        assert_eq!(shown.parent, LocationParent::Location(root.location()));
        assert_eq!(shown.alpha(), 1.0);
        assert_eq!(
            transform_value(&changes, shown.transform),
            Some(translation(-500))
        );
        assert_eq!(
            transitions_of(&changes, entering.location()),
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

        let followed_leaders: Vec<_> = changes
            .iter()
            .filter_map(|change| match transition(change, follower.location()) {
                Some((_, TransitionKind::Follow { leader })) => Some(leader),
                _ => None,
            })
            .collect();
        assert_eq!(followed_leaders, [leader.location()]);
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

        assert!(shown_at_once(&changes, follower.location()).is_some());
        assert!(transitions_of(&changes, follower.location()).is_empty());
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

        assert!(shown_at_once(&changes, follower.location()).is_some());
        assert!(transitions_of(&changes, follower.location()).is_empty());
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

        let shown = shown_at_once(&changes, follower.location()).expect("is shown again");
        assert_eq!(shown.parent, LocationParent::Location(root.location()));
        assert!(transitions_of(&changes, follower.location()).is_empty());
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
async fn a_setter_animates_on_a_visible_item_that_moved() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut new_group = Arrangement::new(Probe::extent());
        let mut moved = Arrangement::new(Probe::extent());
        let mut child = leaf(10);
        moved.insert_at(0.into(), &mut child, 0);
        root.insert_at(0.into(), &mut moved, 0);
        lay_out_animating();

        // No run has placed the new parent yet, but the moved item is still where it was.
        new_group.insert_at(0.into(), &mut moved, 0);
        root.insert_at(0.into(), &mut new_group, 0);

        assert_eq!(moved.animation_mode(), AnimationMode::Animate);
        assert_eq!(child.animation_mode(), AnimationMode::Animate);
        assert_eq!(new_group.animation_mode(), AnimationMode::Snap);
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
            lay_out_once();
            take_scene_changes()
        };
        root.set_child_input(&first, 20);
        root.set_child_input(&second, 120);
        let animated = lay_out_animating();

        for item in [&first, &second] {
            assert!(shown_at_once(&snapped, item.location()).is_some());
            assert!(transitions_of(&snapped, item.location()).is_empty());
            assert_eq!(
                transitions_of(&animated, item.location())[0].1,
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
        let first = lay_out_resizing()
            .0
            .take(&item)
            .expect("the first size")
            .apply(|_| current_mode());

        item.set_measured(Size([20, 10, 0]));
        let later = lay_out_resizing()
            .0
            .take(&item)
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

        let mut panel = Panel {
            item: Arrangement::new(Probe::extent()),
            applied_in: None,
            child,
        };
        panel.item.insert_at(0.into(), &mut panel.child.item, 0);
        panel.child.item.set_measured(Size([20, 10, 0]));
        root.insert_at(0.into(), &mut panel.item, 0);
        let (mut resizes, _) = lay_out_resizing();
        panel.apply_layout(&mut resizes);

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
        assert!(stale.target_box().is_some());

        drop(dropped);
        let mut reusing = leaf(10);
        root.insert_at(0.into(), &mut reusing, 0);
        lay_out_animating();

        assert_eq!(slot_of(reusing.to_ref()), slot_of(stale));
        assert!(reusing.to_ref().target_box().is_some());
        assert_eq!(stale.target_box(), None);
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
                .target_box()
                .is_some_and(|target| target.visible)
        );

        drop(parent);
        assert!(needs_layout());
        let changes = lay_out_animating();

        let hidden = shown_at_once(&changes, child.location()).expect("is moved");
        assert_eq!(hidden.parent, LocationParent::Root(LocationSpace::World));
        assert_eq!(hidden.alpha(), 0.0);
        assert!(transitions_of(&changes, child.location()).is_empty());
        assert_eq!(child.to_ref().target_box(), None);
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
        panel.detach();
        lay_out_animating();

        text.set_measured(Size([20, 10, 0]));
        let (resizes, changes) = lay_out_resizing();

        assert!(resizes.is_empty());
        assert!(!changes.iter().any(|change| names(change, text.location())));
        root.insert_at(0.into(), &mut panel, 0);
        assert!(lay_out_resizing().0.take(&text).is_some());
    })
    .await;
}

#[tokio::test]
async fn an_item_attached_again_at_its_last_size_gets_it_again_and_snaps_to_it() {
    with_layout_task(async {
        let mut root = root(Probe::fixed([1000, 100, 0]));
        let mut item = leaf(10);
        root.insert_at(0.into(), &mut item, 0);
        lay_out_animating();
        item.detach();
        lay_out_animating();

        root.insert_at(0.into(), &mut item, 0);
        let (mut resizes, _) = lay_out_resizing();

        let applied_in = resizes.take(&item).map(mode_applied_in);
        assert_eq!(applied_in, Some(AnimationMode::Snap));
        assert!(root.resized_below());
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
        item.detach();
        lay_out_animating();

        item.set_measured(Size([20, 10, 0]));
        root.insert_at(0.into(), &mut item, 0);
        let applied_in = lay_out_resizing()
            .0
            .take(&item)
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
            transitions_of(&changes, item.location()),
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
        let transform = shown_at_once(&first_changes, item.location())
            .expect("is shown")
            .transform;
        panel.detach();
        lay_out_animating();

        item.set_measured(Size([20, 10, 0]));
        root.insert_at(0.into(), &mut panel, 0);
        let (mut resizes, changes) = lay_out_resizing();
        let applied_in = resizes
            .take(&item)
            .expect("the new size")
            .apply(|_| current_mode());

        assert_eq!(
            transform_value(&changes, transform),
            Some(translation(-500))
        );
        assert_eq!(
            transitions_of(&changes, item.location()),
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
        panel.detach();
        lay_out_animating();
        text.set_measured(Size([20, 10, 0]));
        lay_out_animating();

        root.insert_at(0.into(), &mut panel, 0);
        assert!(lay_out_resizing().0.take(&text).is_some());
    })
    .await;
}

#[tokio::test]
async fn a_change_below_an_unchanged_arrangement_is_placed_when_its_panel_moves_into_a_new_popup() {
    with_layout_task(async {
        let mut root = root(Probe::fixed([1000, 100, 0]));
        let mut anchor = leaf(10);
        let mut panel = Arrangement::new(Probe::extent());
        let mut body = Arrangement::new(Probe::extent());
        let mut title = Arrangement::new(Probe::fixed([100, 10, 0]));
        let mut text = leaf(10);
        title.insert_at(0.into(), &mut text, 0);
        body.insert_at(0.into(), &mut title, 0);
        panel.insert_at(0.into(), &mut body, 0);
        root.insert_at(0.into(), &mut anchor, 0);
        root.insert_at(1.into(), &mut panel, 10);
        lay_out_animating();

        let mut popup = Arrangement::new(Probe::extent());
        popup.anchor_to(anchor.to_ref(), pinned(Vector3::X, Vector3::ZERO));
        popup.insert_at(0.into(), &mut panel, 0);
        text.set_measured(Size([20, 10, 0]));
        let (mut resizes, _) = lay_out_resizing();

        let new_size = resizes.take(&text).map(|resize| resize.apply(|size| size));
        assert_eq!(new_size, Some(Size3::from((20.0, 10.0, 0.0))));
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

        let hidden = shown_at_once(&changes, item.location()).expect("is moved");
        assert_eq!(hidden.parent, LocationParent::Root(LocationSpace::World));
        assert_eq!(hidden.alpha(), 0.0);
    })
    .await;
}

#[tokio::test]
async fn an_item_moved_into_an_arrangement_detached_before_it_is_hidden() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut detached = Arrangement::new(Probe::extent());
        let mut item = leaf(10);
        root.insert_at(0.into(), &mut detached, 0);
        root.insert_at(1.into(), &mut item, 0);
        lay_out_animating();

        // The run hides the arrangement first, and its walk reaches the item from there.
        detached.detach();
        detached.insert_at(0.into(), &mut item, 0);
        let changes = lay_out_animating();

        let hidden = shown_at_once(&changes, item.location()).expect("is moved");
        assert_eq!(hidden.parent, LocationParent::Root(LocationSpace::World));
        assert_eq!(hidden.alpha(), 0.0);
    })
    .await;
}

#[tokio::test]
async fn an_item_detached_below_a_hidden_arrangement_leaves_its_location() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut panel = Arrangement::new(Probe::extent());
        let mut item = leaf(10);
        root.insert_at(0.into(), &mut panel, 0);
        panel.insert_at(0.into(), &mut item, 0);
        lay_out_animating();
        panel.detach();
        lay_out_animating();

        item.detach();
        let changes = lay_out_animating();

        // Under the arrangement's location, it would show again together with the arrangement.
        let hidden = shown_at_once(&changes, item.location()).expect("is moved");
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
        let transform = shown_at_once(&first_changes, item.location())
            .expect("is shown")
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
        let mut space_anchored = leaf(10);
        let mut item_anchored = leaf(10);
        space_anchored.anchor_to(LocationSpace::World, pinned(Vector3::ZERO, Vector3::ZERO));
        item_anchored.anchor_to(resized.to_ref(), pinned(Vector3::X, Vector3::ZERO));
        let mut resizes = Resizes::default();
        in_transaction::<DroppedChange, _>(|| {
            lay_out(&mut resizes, |resizes| {
                for item in [&moved, &resized, &space_anchored, &item_anchored] {
                    let _first_size = resizes.take(item);
                }
            });
        });

        let mut runs = [0; 4];
        for (round, allocations) in runs.iter_mut().enumerate() {
            let step = round as u32 + 1;
            match round % 2 {
                0 => root.set_child_input(&moved, step as i32),
                _ => resized.set_measured(Size([10 + step, 10, 0])),
            }
            let walk = |resizes: &mut Resizes| {
                let _size = resizes.take(&resized);
            };
            let ((allocated, ()), _) = in_transaction::<DroppedChange, _>(|| {
                allocations_of(|| lay_out(&mut resizes, walk))
            });
            *allocations = allocated;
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

        let shown = shown_at_once(&changes, anchored.location()).expect("is shown");
        assert_eq!(shown.parent, LocationParent::Location(anchor.location()));
        assert_eq!(
            transform_value(&changes, shown.transform),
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
            transitions_of(&changes, anchored.location()),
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
            transitions_of(&resized_changes, anchored.location()),
            [(translation(-10), Kind::Animate)]
        );
        assert_eq!(
            transitions_of(&reanchored_changes, anchored.location()),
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
            transitions_of(&changes, anchor.location()),
            [(translation(50), Kind::Animate)]
        );
    })
    .await;
}

#[tokio::test]
async fn a_moved_arrangement_does_not_place_its_children_again() {
    with_layout_task(async {
        let mut root = root(Probe::fixed([1000, 100, 0]));
        let mut panel = Arrangement::new(Probe::extent());
        let mut inner = leaf(10);
        panel.insert_at(0.into(), &mut inner, 0);
        root.insert_at(0.into(), &mut panel, 0);
        lay_out_animating();
        let calls = calls_of(&panel);

        root.set_child_input(&panel, 50);
        lay_out_animating();

        assert_eq!(calls_of(&panel), calls);
    })
    .await;
}

#[tokio::test]
async fn an_arrangement_whose_anchoring_changes_does_not_place_its_children_again() {
    with_layout_task(async {
        let mut popup = Arrangement::new(Probe::extent());
        let mut inner = leaf(10);
        popup.insert_at(0.into(), &mut inner, 0);
        popup.anchor_to(LocationSpace::World, pinned(Vector3::ZERO, Vector3::ZERO));
        lay_out_animating();
        let calls = calls_of(&popup);

        let moved = Anchoring {
            transform: translation(50),
            ..pinned(Vector3::ZERO, Vector3::ZERO)
        };
        popup.anchor_to(LocationSpace::World, moved);
        let changes = lay_out_animating();

        assert_eq!(calls_of(&popup), calls);
        assert_eq!(
            transitions_of(&changes, popup.location()),
            [(translation(50), Kind::Animate)]
        );
    })
    .await;
}

/// Its location kept its values while it was hidden, but an animation from before may still move
/// it.
#[tokio::test]
async fn an_item_shown_again_where_it_was_is_shown_there_at_once() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut panel = Arrangement::new(Probe::extent());
        let mut item = leaf(10);
        panel.insert_at(0.into(), &mut item, 40);
        root.insert_at(0.into(), &mut panel, 0);
        lay_out_animating();
        panel.detach();
        lay_out_animating();

        root.insert_at(0.into(), &mut panel, 0);
        let changes = lay_out_animating();

        assert!(shown_at_once(&changes, item.location()).is_some());
    })
    .await;
}

/// The item's last placement already has the values that hide it, but it may still be fading out.
#[tokio::test]
async fn a_detached_item_that_was_placed_invisibly_is_hidden_at_once() {
    with_layout_task(async {
        let mut item = leaf(10);
        let invisible = Anchoring {
            visible: false,
            ..pinned(Vector3::ZERO, Vector3::ZERO)
        };
        item.anchor_to(LocationSpace::World, invisible);
        lay_out_animating();

        item.detach();
        let changes = lay_out_animating();

        assert!(shown_at_once(&changes, item.location()).is_some());
    })
    .await;
}

/// An animating item stays visible whatever is above it, so each item below needs its own change.
#[tokio::test]
async fn a_detached_item_ends_the_animations_below_it() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut panel = Arrangement::new(Probe::extent());
        let mut nested = Arrangement::new(Probe::extent());
        let mut item = leaf(10);
        nested.insert_at(0.into(), &mut item, 0);
        panel.insert_at(0.into(), &mut nested, 0);
        root.insert_at(0.into(), &mut panel, 0);
        lay_out_animating();

        // The nested arrangement counts as moved, so it is hidden from the list as well.
        nested.detach();
        panel.insert_at(0.into(), &mut nested, 0);
        panel.detach();
        let changes = lay_out_animating();

        assert!(shown_at_once(&changes, nested.location()).is_some());
        assert!(shown_at_once(&changes, item.location()).is_some());
    })
    .await;
}

#[tokio::test]
async fn an_arrangement_moved_into_one_that_no_run_places_ends_the_animations_below_it() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut unplaced = Arrangement::new(Probe::extent());
        let mut moved = Arrangement::new(Probe::extent());
        let mut item = leaf(10);
        moved.insert_at(0.into(), &mut item, 0);
        root.insert_at(0.into(), &mut moved, 0);
        lay_out_animating();

        // Attached and detached, so the run hides `unplaced` first and reaches the moved
        // arrangement from there.
        root.insert_at(0.into(), &mut unplaced, 0);
        unplaced.detach();
        unplaced.insert_at(0.into(), &mut moved, 0);
        let changes = lay_out_animating();

        assert!(shown_at_once(&changes, item.location()).is_some());
    })
    .await;
}

#[tokio::test]
async fn an_item_that_turns_invisible_at_once_ends_the_animations_below_it() {
    with_layout_task(async {
        let mut panel = Arrangement::new(Probe::extent());
        let mut nested = Arrangement::new(Probe::extent());
        let mut item = leaf(10);
        let mut anchored = leaf(20);
        nested.insert_at(0.into(), &mut item, 0);
        panel.insert_at(0.into(), &mut nested, 0);
        anchored.anchor_to(nested.to_ref(), pinned(Vector3::X, Vector3::ZERO));
        let visible = pinned(Vector3::ZERO, Vector3::ZERO);
        panel.anchor_to(LocationSpace::World, visible);
        lay_out_animating();

        let invisible = Anchoring {
            visible: false,
            ..visible
        };
        panel.anchor_to(LocationSpace::World, invisible);
        let snapped = {
            let _snap = task_context::snap_scope();
            lay_out_once();
            take_scene_changes()
        };

        assert!(shown_at_once(&snapped, item.location()).is_some());
        assert!(shown_at_once(&snapped, anchored.location()).is_some());

        panel.anchor_to(LocationSpace::World, visible);
        lay_out_animating();
        panel.anchor_to(LocationSpace::World, invisible);
        let fading = lay_out_animating();

        assert!(!fading.iter().any(|change| names(change, item.location())));
    })
    .await;
}

#[tokio::test]
async fn an_item_moved_below_an_invisible_one_at_once_ends_the_animations_below_it() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut invisible = Arrangement::new(Probe::extent());
        let mut moved = Arrangement::new(Probe::extent());
        let mut item = leaf(10);
        invisible.anchor_to(
            LocationSpace::World,
            Anchoring {
                visible: false,
                ..pinned(Vector3::ZERO, Vector3::ZERO)
            },
        );
        moved.insert_at(0.into(), &mut item, 0);
        root.insert_at(0.into(), &mut moved, 0);
        lay_out_animating();

        invisible.insert_at(0.into(), &mut moved, 0);
        let snapped = {
            let _snap = task_context::snap_scope();
            lay_out_once();
            take_scene_changes()
        };

        assert!(shown_at_once(&snapped, item.location()).is_some());
    })
    .await;
}

#[tokio::test]
async fn an_anchor_is_placed_before_the_items_anchored_to_it() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        // Equal link counts would place the items in creation order, so the last item to place is
        // created first.
        let mut anchored = leaf(20);
        let mut anchor = leaf(10);
        let mut base = leaf(10);
        root.insert_at(0.into(), &mut base, 0);
        anchored.anchor_to(anchor.to_ref(), pinned(Vector3::X, Vector3::ZERO));
        anchor.anchor_to(base.to_ref(), pinned(Vector3::X, Vector3::ZERO));
        lay_out_animating();

        anchor.set_measured(Size([30, 10, 0]));
        let changes = lay_out_animating();

        assert_eq!(
            transitions_of(&changes, anchored.location()),
            [(translation(30), Kind::Animate)]
        );
    })
    .await;
}

#[tokio::test]
async fn an_arrangement_below_an_item_anchored_arrangement_is_placed_once_when_both_change() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut anchor = leaf(10);
        let mut popup = Arrangement::new(Probe::extent());
        let mut nested = Arrangement::new(Probe::fixed([100, 10, 0]));
        let mut inner = leaf(10);
        root.insert_at(0.into(), &mut anchor, 0);
        nested.insert_at(0.into(), &mut inner, 0);
        popup.insert_at(0.into(), &mut nested, 0);
        popup.anchor_to(anchor.to_ref(), pinned(Vector3::X, Vector3::ZERO));
        lay_out_animating();
        let (_, places) = calls_of(&nested);

        inner.set_measured(Size([20, 10, 0]));
        popup.set_child_input(&nested, 50);
        lay_out_animating();

        assert_eq!(calls_of(&nested).1, places + 1);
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

        assert_eq!(anchored.to_ref().target_box(), None);
        assert_eq!(anchored.animation_mode(), AnimationMode::Snap);
        assert!(shown_at_once(&hiding_changes, anchored.location()).is_some());
        root.insert_at(0.into(), &mut panel, 0);
        let changes = lay_out_animating();
        assert_eq!(
            transitions_of(&changes, anchored.location()),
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

        let hidden = shown_at_once(&changes, anchored.location()).expect("is moved");
        assert_eq!(hidden.parent, LocationParent::Root(LocationSpace::World));
        assert_eq!(hidden.alpha(), 0.0);
        assert_eq!(anchored.to_ref().target_box(), None);
    })
    .await;
}

#[tokio::test]
async fn a_target_box_composes_along_an_anchor() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut anchor = leaf(10);
        let mut anchored = leaf(20);
        root.insert_at(0.into(), &mut anchor, 40);
        anchored.anchor_to(anchor.to_ref(), pinned(Vector3::X, Vector3::ZERO));
        lay_out_animating();

        let target = anchored.to_ref().target_box().expect("is placed");

        assert_eq!(target.bounds.pivoted_at_origin(), translation(50));
        assert_eq!(target.bounds.size, Size3::from((20.0, 10.0, 0.0)));
        assert_eq!(target.space, LocationSpace::World);
        assert!(target.visible);
    })
    .await;
}

#[tokio::test]
async fn a_moved_item_and_the_items_below_it_have_no_target_box_until_the_next_run() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut target = Arrangement::new(Probe::extent());
        let mut moved = Arrangement::new(Probe::extent());
        let mut child = leaf(10);
        let mut anchored = leaf(10);
        moved.insert_at(0.into(), &mut child, 0);
        root.insert_at(0.into(), &mut target, 0);
        root.insert_at(1.into(), &mut moved, 0);
        root.insert_at(2.into(), &mut anchored, 0);
        lay_out_animating();

        target.insert_at(0.into(), &mut moved, 0);
        anchored.anchor_to(LocationSpace::World, pinned(Vector3::ZERO, Vector3::ZERO));
        let items = [moved.to_ref(), child.to_ref(), anchored.to_ref()];
        let before_run = items.map(LayoutItemRef::target_box);
        lay_out_animating();
        let after_run = items.map(LayoutItemRef::target_box);

        assert_eq!(before_run, [None, None, None]);
        assert!(after_run.iter().all(Option::is_some));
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
        outpost.anchor_outpost(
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
        let mut root = root(Probe::extent());
        let mut owner = leaf(10);
        let mut outpost = leaf(10);
        root.insert_at(0.into(), &mut owner, 0);
        outpost.anchor_outpost(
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
#[should_panic(expected = "or an item above its owner, is detached")]
async fn a_resize_of_an_outpost_whose_owner_hangs_from_a_detached_item_panics() {
    with_layout_task(async {
        let mut detached = Arrangement::new(Probe::extent());
        let mut owner = leaf(10);
        let mut outpost = leaf(10);
        detached.insert_at(0.into(), &mut owner, 0);
        outpost.anchor_outpost(
            LocationSpace::World,
            pinned(Vector3::ZERO, Vector3::ZERO),
            &owner,
        );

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
#[should_panic(expected = "did not take the size")]
async fn a_leaf_whose_size_the_walk_leaves_panics() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut untaken = leaf(10);
        root.insert_at(0.into(), &mut untaken, 0);

        lay_out(&mut Resizes::default(), |_| {});
    })
    .await;
}

#[tokio::test]
async fn an_arrangements_size_that_the_walk_leaves_is_forgotten() {
    with_layout_task(async {
        let root = root(Probe::extent());
        let mut resizes = Resizes::default();

        lay_out(&mut resizes, |_| {});

        assert!(resizes.take(&root).is_none());
    })
    .await;
}

#[tokio::test]
#[should_panic(expected = "changed the layout while it applied its size")]
async fn a_walk_that_changes_a_measurement_panics() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut item = leaf(10);
        root.insert_at(0.into(), &mut item, 0);

        lay_out(&mut Resizes::default(), |resizes| {
            let _first_size = resizes.take(&item);
            item.set_measured(Size([20, 10, 0]));
        });
    })
    .await;
}

#[tokio::test]
async fn an_exited_control_leaves_its_arrangement_at_once_and_fades_where_it_was_placed() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        // Hiding would move the location to the world's root, which only shows in another space.
        root.anchor_to(LocationSpace::Camera, pinned(Vector3::ZERO, Vector3::ZERO));
        let mut panel = Arrangement::new(Probe::extent());
        let mut control = SizeRecorder::new(leaf(10));
        let mut kept = leaf(20);
        root.insert_at(0.into(), &mut panel, 100);
        panel.insert_at(0.into(), &mut control.item, 5);
        panel.insert_at(1.into(), &mut kept, 30);
        lay_out_animating();
        let location = control.item.location();

        let exit_changes = exit_animating(control);
        let children = inputs_and_widths(&panel);
        let run_changes = lay_out_animating();

        assert_eq!(children, (vec![30], vec![20]));
        assert_eq!(exit_changes.len(), 1);
        assert_eq!(
            fade_outs_of(&exit_changes, location),
            [(LocationSpace::Camera, translation(105))]
        );
        assert!(!run_changes.iter().any(|change| names(change, location)));
    })
    .await;
}

#[tokio::test]
async fn an_exited_control_drops_when_its_fade_has_ended_also_when_an_item_above_moves() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut panel = Arrangement::new(Probe::extent());
        let mut control = SizeRecorder::new(leaf(10));
        root.insert_at(0.into(), &mut panel, 0);
        panel.insert_at(0.into(), &mut control.item, 0);
        lay_out_animating();
        let location = control.item.location();

        let mut changes = exit_animating(control);
        let fade = changes
            .iter()
            .find_map(|change| match transition(change, location) {
                Some((_, TransitionKind::Animate(timing))) => Some(timing),
                _ => None,
            })
            .expect("the control fades");
        let fade_end = fade.start_time + fade.duration;
        changes.extend(refresh_at(fade.start_time + fade.duration / 2));
        root.set_child_input(&panel, 50);
        changes.extend(lay_out_animating());
        changes.extend(refresh_at(fade_end - Duration::from_millis(1)));
        let end_changes = refresh_at(fade_end);

        assert_eq!(
            transitions_of(&changes, panel.location()),
            [(translation(50), Kind::Animate)]
        );
        // The fade is the only change of the location until its control drops.
        assert_eq!(
            changes
                .iter()
                .filter(|change| names(change, location))
                .count(),
            1
        );
        assert!(end_changes.iter().any(|change| ended(change, location)));
    })
    .await;
}

/// The items below an exiting one no longer count as placed, but they are visible until its fade
/// ends.
#[tokio::test]
async fn an_item_detached_below_an_exiting_one_ends_the_animations_below_it() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut nested = Arrangement::new(Probe::extent());
        let mut item = leaf(10);
        let mut panel = Composite {
            item: Arrangement::new(Probe::extent()),
            leaves: Vec::new(),
        };
        nested.insert_at(0.into(), &mut item, 0);
        panel.item.insert_at(0.into(), &mut nested, 0);
        root.insert_at(0.into(), &mut panel.item, 0);
        lay_out_animating();
        exit_animating(panel);
        lay_out_animating();

        nested.detach();
        let changes = lay_out_animating();

        assert!(shown_at_once(&changes, nested.location()).is_some());
        assert!(shown_at_once(&changes, item.location()).is_some());
    })
    .await;
}

#[tokio::test]
async fn a_control_that_exits_before_a_run_showed_it_drops_at_once() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        lay_out_animating();
        let mut control = SizeRecorder::new(leaf(10));
        root.insert_at(0.into(), &mut control.item, 0);
        let location = control.item.location();

        let changes = exit_animating(control);

        assert!(changes.iter().any(|change| ended(change, location)));
        assert!(transitions_of(&changes, location).is_empty());
    })
    .await;
}

#[tokio::test]
async fn a_control_that_exits_in_a_snap_scope_drops_at_once() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut control = SizeRecorder::new(leaf(10));
        root.insert_at(0.into(), &mut control.item, 0);
        lay_out_animating();
        let location = control.item.location();

        let changes = {
            let _snap = task_context::snap_scope();
            exit_animating(control)
        };

        assert!(changes.iter().any(|change| ended(change, location)));
        assert!(transitions_of(&changes, location).is_empty());
    })
    .await;
}

#[tokio::test]
async fn an_invisibly_placed_control_that_exits_drops_at_once() {
    with_layout_task(async {
        let mut control = SizeRecorder::new(leaf(10));
        let invisible = Anchoring {
            visible: false,
            ..pinned(Vector3::ZERO, Vector3::ZERO)
        };
        control.item.anchor_to(LocationSpace::World, invisible);
        lay_out_animating();
        let location = control.item.location();

        let changes = exit_animating(control);

        assert!(changes.iter().any(|change| ended(change, location)));
        assert!(transitions_of(&changes, location).is_empty());
    })
    .await;
}

#[tokio::test]
async fn a_control_that_exits_after_a_move_that_no_run_placed_drops_at_once() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut target = Arrangement::new(Probe::extent());
        let mut control = SizeRecorder::new(leaf(10));
        root.insert_at(0.into(), &mut target, 0);
        root.insert_at(1.into(), &mut control.item, 0);
        lay_out_animating();
        let location = control.item.location();

        target.insert_at(0.into(), &mut control.item, 0);
        let changes = exit_animating(control);

        assert!(changes.iter().any(|change| ended(change, location)));
        assert!(transitions_of(&changes, location).is_empty());
    })
    .await;
}

#[tokio::test]
async fn an_outpost_in_another_space_fades_there_when_its_owner_exits() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut owner = Arrangement::new(Probe::extent());
        let mut outpost = leaf(10);
        root.insert_at(0.into(), &mut owner, 0);
        outpost.anchor_outpost(
            LocationSpace::Camera,
            pinned(Vector3::ZERO, Vector3::X),
            &owner,
        );
        lay_out_animating();
        let location = outpost.location();

        let changes = exit_animating(Composite {
            item: owner,
            leaves: vec![outpost],
        });

        assert_eq!(
            fade_outs_of(&changes, location),
            [(LocationSpace::Camera, translation(-10))]
        );
    })
    .await;
}

#[tokio::test]
async fn an_outpost_of_a_child_control_fades_when_the_control_above_exits() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut panel = Arrangement::new(Probe::extent());
        let mut child = leaf(10);
        let mut outpost = leaf(10);
        root.insert_at(0.into(), &mut panel, 0);
        panel.insert_at(0.into(), &mut child, 0);
        outpost.anchor_outpost(
            LocationSpace::World,
            pinned(Vector3::ZERO, Vector3::X),
            &child,
        );
        lay_out_animating();
        let location = outpost.location();

        let changes = exit_animating(Composite {
            item: panel,
            leaves: vec![child, outpost],
        });

        assert_eq!(
            fade_outs_of(&changes, location),
            [(LocationSpace::World, translation(-10))]
        );
    })
    .await;
}

#[tokio::test]
async fn an_outpost_placed_below_an_exiting_item_fades_with_it_and_gets_no_change_of_its_own() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut owner = Arrangement::new(Probe::extent());
        let mut child = leaf(10);
        let mut outpost = leaf(10);
        root.insert_at(0.into(), &mut owner, 0);
        owner.insert_at(0.into(), &mut child, 0);
        outpost.anchor_outpost(child.to_ref(), pinned(Vector3::X, Vector3::ZERO), &owner);
        lay_out_animating();
        let (owner_location, outpost_location) = (owner.location(), outpost.location());

        let mut changes = exit_animating(Composite {
            item: owner,
            leaves: vec![child, outpost],
        });
        changes.extend(lay_out_animating());

        assert_eq!(
            fade_outs_of(&changes, owner_location),
            [(LocationSpace::World, translation(0))]
        );
        assert!(!changes.iter().any(|change| names(change, outpost_location)));
    })
    .await;
}

#[tokio::test]
async fn an_outpost_of_an_outpost_fades_when_the_first_owner_exits() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut owner = Arrangement::new(Probe::extent());
        let mut outpost = leaf(10);
        let mut outer_outpost = leaf(20);
        root.insert_at(0.into(), &mut owner, 0);
        let anchoring = pinned(Vector3::ZERO, Vector3::X);
        outpost.anchor_outpost(LocationSpace::World, anchoring, &owner);
        outer_outpost.anchor_outpost(LocationSpace::World, anchoring, &outpost);
        lay_out_animating();
        let locations = [outpost.location(), outer_outpost.location()];

        let changes = exit_animating(Composite {
            item: owner,
            leaves: vec![outpost, outer_outpost],
        });

        assert_eq!(
            locations.map(|location| fade_outs_of(&changes, location)),
            [
                [(LocationSpace::World, translation(-10))],
                [(LocationSpace::World, translation(-20))]
            ]
        );
    })
    .await;
}

#[tokio::test]
async fn an_outpost_anchored_to_another_outpost_fades_with_it_whatever_was_created_first() {
    with_layout_task(async {
        for inner_first in [false, true] {
            let mut root = root(Probe::extent());
            let mut owner = Arrangement::new(Probe::extent());
            let (mut upper, mut inner) = (leaf(10), leaf(10));
            if inner_first {
                mem::swap(&mut upper, &mut inner);
            }
            root.insert_at(0.into(), &mut owner, 0);
            let anchoring = pinned(Vector3::ZERO, Vector3::X);
            upper.anchor_outpost(LocationSpace::World, anchoring, &owner);
            inner.anchor_outpost(upper.to_ref(), anchoring, &owner);
            lay_out_animating();
            let locations = [upper.location(), inner.location()];

            let changes = exit_animating(Composite {
                item: owner,
                leaves: vec![upper, inner],
            });

            assert_eq!(
                locations.map(|location| fade_outs_of(&changes, location).len()),
                [1, 0]
            );
        }
    })
    .await;
}

#[tokio::test]
async fn an_item_inserted_again_below_an_item_that_then_exits_fades_with_it() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut panel = Arrangement::new(Probe::extent());
        let mut child = leaf(10);
        root.insert_at(0.into(), &mut panel, 0);
        panel.insert_at(0.into(), &mut child, 0);
        lay_out_animating();
        let location = child.location();

        panel.insert_at(0.into(), &mut child, 5);
        let mut changes = exit_animating(Composite {
            item: panel,
            leaves: vec![child],
        });
        changes.extend(lay_out_animating());

        assert!(!changes.iter().any(|change| names(change, location)));
    })
    .await;
}

#[tokio::test]
async fn an_exiting_item_anchored_to_its_own_outpost_fades_out() {
    with_layout_task(async {
        let root = root(Probe::extent());
        let mut item = Arrangement::new(Probe::extent());
        let mut outpost = leaf(10);
        let anchoring = pinned(Vector3::ZERO, Vector3::ZERO);
        outpost.anchor_outpost(LocationSpace::World, anchoring, &item);
        item.anchor_outpost(outpost.to_ref(), anchoring, &root);
        lay_out_animating();
        let locations = [item.location(), outpost.location()];

        let changes = exit_animating(Composite {
            item,
            leaves: vec![outpost],
        });

        assert_eq!(
            locations.map(|location| fade_outs_of(&changes, location).len()),
            [1, 1]
        );
    })
    .await;
}

#[tokio::test]
async fn an_item_moved_out_from_below_an_exited_item_enters() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut panel = Arrangement::new(Probe::extent());
        let mut item = leaf(10);
        item.set_entry(Entry::From(Box::new(translation(-500))));
        root.insert_at(0.into(), &mut panel, 0);
        panel.insert_at(0.into(), &mut item, 0);
        let first_changes = lay_out_animating();
        let transform = shown_at_once(&first_changes, item.location())
            .expect("is shown")
            .transform;
        exit_animating(Composite {
            item: panel,
            leaves: Vec::new(),
        });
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
async fn the_nearer_item_is_hit() {
    with_layout_task(async {
        let _far = target_at_depth(LocationSpace::World, -50.0);
        let near = target_at_depth(LocationSpace::World, 50.0);
        let _farther = target_at_depth(LocationSpace::World, -100.0);
        lay_out_animating();

        assert_eq!(item_hit_at(5.0), Some(near.to_ref()));
    })
    .await;
}

/// The winners lie behind the others by half the epsilon, as rounding may place them.
#[tokio::test]
async fn of_coplanar_items_the_higher_hit_layer_wins_and_then_the_higher_link_count() {
    with_layout_task(async {
        let mut covered = target_at_depth(LocationSpace::World, 0.0);
        let covering = target_at_depth(covered.to_ref(), z_behind(0.5 * COPLANAR_T_EPSILON));
        lay_out_animating();
        assert_eq!(item_hit_at(5.0), Some(covering.to_ref()));

        covered.set_hit_layer(1);

        assert_eq!(item_hit_at(5.0), Some(covered.to_ref()));

        let mut behind = target_at_depth(LocationSpace::World, z_behind(COPLANAR_T_EPSILON / 2.0));
        behind.set_hit_layer(2);
        lay_out_animating();

        assert_eq!(item_hit_at(5.0), Some(behind.to_ref()));
    })
    .await;
}

#[tokio::test]
async fn a_hit_coplanar_only_with_one_behind_the_nearest_never_wins() {
    with_layout_task(async {
        let depths = [0.0, 0.8, 1.6].map(|epsilons| z_behind(epsilons * COPLANAR_T_EPSILON));
        let [_nearest, coplanar, _behind] = [0, 1, 2].map(|index| {
            let mut item = target_at_depth(LocationSpace::World, depths[index]);
            item.set_hit_layer(index as i16);
            item
        });
        lay_out_animating();

        assert_eq!(item_hit_at(5.0), Some(coplanar.to_ref()));
    })
    .await;
}

/// The camera is as close as one that frames content nested down to a scale of 1e-8, where rounding
/// separates the two items most.
#[tokio::test]
async fn items_in_one_plane_stay_coplanar_at_deep_nesting() {
    with_layout_task(async {
        const DEEP: f64 = 1e-8;
        let plane = Transform::new(
            (3210.7, -2134.9, 0.0),
            Quaternion::from_rotation_y(0.4),
            DEEP,
        );
        let mut covered = coplanar_target(LocationSpace::World, plane);
        covered.set_hit_layer(1);
        // Several, because rounding may move one of them behind `covered`, where it cannot win.
        let _covering = [0.0, 11.3, 23.9, 37.7, 41.1, 59.3].map(|x| {
            let inset = Transform::new((-x, -x, 0.0), Quaternion::IDENTITY, 0.37);
            coplanar_target(covered.to_ref(), inset)
        });
        lay_out_animating();

        let look_at = Transform {
            scale: 1.0,
            ..plane
        };
        let fovy = PixelCamera::DEFAULT_FOVY;
        let distance = PixelCamera::pixel_perfect_distance(fovy) * DEEP;
        let camera = PixelCamera::look_at(look_at, distance, fovy);
        let geometry = RenderGeometry::new(SizePx::new(1000, 700), camera);
        let hit = hit_test::<()>(&geometry, Point::new(530.0, 370.0));
        assert_eq!(hit.map(|hit| hit.item), Some(covered.to_ref()));
    })
    .await;
}

#[tokio::test]
async fn a_camera_space_item_is_hit_before_a_nearer_world_space_item() {
    with_layout_task(async {
        let camera = target_at_depth(LocationSpace::Camera, -50.0);
        let _world = target_at_depth(LocationSpace::World, 50.0);
        lay_out_animating();

        assert_eq!(item_hit_at(5.0), Some(camera.to_ref()));
    })
    .await;
}

#[tokio::test]
async fn the_ray_passes_an_item_without_a_hit_target() {
    with_layout_task(async {
        let behind = target_at_depth(LocationSpace::World, 0.0);
        let _in_front = leaf_at_depth(LocationSpace::World, 50.0);
        lay_out_animating();

        assert_eq!(item_hit_at(5.0), Some(behind.to_ref()));
    })
    .await;
}

#[tokio::test]
async fn an_invisible_item_and_the_items_below_it_are_not_hit() {
    with_layout_task(async {
        let mut panel = root(Probe::extent());
        let mut child = leaf(10);
        panel.insert_at(0.into(), &mut child, 0);
        for item in [&mut *panel, &mut *child] {
            item.set_hit_target(());
        }
        let anchoring = pinned(Vector3::ZERO, Vector3::ZERO);
        lay_out_animating();
        assert_eq!(item_hit_at(5.0), Some(child.to_ref()));

        panel.anchor_to(
            LocationSpace::World,
            Anchoring {
                visible: false,
                ..anchoring
            },
        );
        lay_out_animating();

        assert_eq!(item_hit_at(5.0), None);
    })
    .await;
}

#[tokio::test]
async fn a_visible_outpost_of_an_invisible_owner_is_hit() {
    with_layout_task(async {
        let mut owner = leaf(10);
        let mut outpost = leaf(10);
        let anchoring = pinned(Vector3::ZERO, Vector3::ZERO);
        owner.anchor_to(
            LocationSpace::World,
            Anchoring {
                visible: false,
                ..anchoring
            },
        );
        outpost.anchor_outpost(LocationSpace::World, anchoring, &owner);
        owner.set_hit_target("owner");
        outpost.set_hit_target("outpost");
        lay_out_animating();

        let hit = hit_test(&render_geometry(), surface_point(5.0)).expect("The outpost is hit");

        assert_eq!((hit.item, hit.target), (outpost.to_ref(), "outpost"));
    })
    .await;
}

#[tokio::test]
async fn a_clipping_item_limits_hits_on_what_it_contains_but_not_on_what_is_anchored_inside() {
    with_layout_task(async {
        let mut list = root(Probe::fixed([20, 10, 0]));
        let mut group = Arrangement::new(Probe::extent());
        let mut row = leaf(40);
        let mut popover = leaf(10);
        list.insert_at(0.into(), &mut group, 0);
        group.insert_at(0.into(), &mut row, 0);
        popover.anchor_to(row.to_ref(), pinned(Vector3::X, Vector3::X));
        row.set_hit_target(());
        lay_out_animating();
        assert_eq!(item_hit_at(35.0), Some(row.to_ref()));

        list.set_clips_contained_hits(true);

        assert_eq!(item_hit_at(15.0), Some(row.to_ref()));
        assert_eq!(item_hit_at(35.0), None);
        popover.set_hit_target(());
        assert_eq!(item_hit_at(35.0), Some(popover.to_ref()));
    })
    .await;
}

#[tokio::test]
async fn a_moved_item_is_not_hit_until_the_next_run_and_an_exited_one_not_at_all() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut control = SizeRecorder::new(target_at_depth(LocationSpace::World, 0.0));
        let item = control.item.to_ref();
        lay_out_animating();
        assert_eq!(item_hit_at(5.0), Some(item));

        root.insert_at(0.into(), &mut control.item, 0);
        assert_eq!(item_hit_at(5.0), None);
        lay_out_animating();
        assert_eq!(item_hit_at(5.0), Some(item));

        exit_animating(control);
        assert_eq!(item_hit_at(5.0), None);
    })
    .await;
}

#[tokio::test]
async fn hit_test_plane_reaches_beyond_a_visible_items_box_and_not_into_an_invisible_one() {
    with_layout_task(async {
        let mut root = root(Probe::extent());
        let mut item = leaf(10);
        root.insert_at(0.into(), &mut item, 100);
        lay_out_animating();
        let point = surface_point(300.0);

        let position =
            hit_test_plane(&render_geometry(), point, item.to_ref()).expect("The plane is hit");
        assert!((position - Vector3::new(200.0, 5.0, 0.0)).length() < 1e-6);

        let anchoring = pinned(Vector3::ZERO, Vector3::ZERO);
        item.anchor_to(
            LocationSpace::World,
            Anchoring {
                visible: false,
                ..anchoring
            },
        );
        lay_out_animating();
        assert_eq!(
            hit_test_plane(&render_geometry(), point, item.to_ref()),
            None
        );
    })
    .await;
}

#[tokio::test]
async fn a_hit_test_allocates_nothing_once_warm() {
    with_layout_task(async {
        let covered = target_at_depth(LocationSpace::World, 0.0);
        let covering = target_at_depth(covered.to_ref(), 0.0);
        lay_out_animating();
        let geometry = render_geometry();
        let point = surface_point(5.0);
        hit_test::<()>(&geometry, point);

        let (allocations, hit) = allocations_of(|| hit_test::<()>(&geometry, point));

        assert_eq!(hit.map(|hit| hit.item), Some(covering.to_ref()));
        assert_eq!(allocations, 0);
    })
    .await;
}

/// The tolerance ADR 0052 sets for coplanar hits.
const COPLANAR_T_EPSILON: f64 = 1e-7;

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

    fn apply_layout(&mut self, resizes: &mut Resizes) {
        if let Some(resize) = resizes.take(&self.item) {
            self.applied_in = Some(mode_applied_in(resize));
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

    fn apply_layout(&mut self, resizes: &mut Resizes) {
        if let Some(resize) = resizes.take(&self.item) {
            self.applied_in = Some(mode_applied_in(resize));
        }
        self.child.apply_layout(resizes);
    }
}

/// A composite control that holds the leaves of its child controls and its outposts.
#[derive(Debug)]
struct Composite {
    item: Arrangement<Probe>,
    #[expect(dead_code, reason = "held so that they drop with the control")]
    leaves: Vec<Leaf>,
}

impl Control for Composite {
    fn layout_item(&self) -> &LayoutItem {
        &self.item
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

/// The kind of a location transition that animates, without its timing, which each run allocates
/// anew.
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

/// Creates a leaf like `leaf_at_depth` with a hit target.
fn target_at_depth(anchor: impl Into<Anchor>, z: f64) -> Leaf {
    let mut item = leaf_at_depth(anchor, z);
    item.set_hit_target(());
    item
}

/// Creates a leaf 1000 wide and high with a hit target, at `transform` from the origin of `anchor`.
fn coplanar_target(anchor: impl Into<Anchor>, transform: Transform) -> Leaf {
    let mut item = Leaf::new(Size([1000, 1000, 0]));
    let anchoring = pinned(Vector3::ZERO, Vector3::ZERO);
    item.anchor_to(
        anchor,
        Anchoring {
            transform,
            ..anchoring
        },
    );
    item.set_hit_target(());
    item
}

/// Creates a leaf 10 wide whose origin lies `z` in front of the origin of `anchor`.
fn leaf_at_depth(anchor: impl Into<Anchor>, z: f64) -> Leaf {
    let mut item = leaf(10);
    let anchoring = pinned(Vector3::ZERO, Vector3::ZERO);
    item.anchor_to(
        anchor,
        Anchoring {
            transform: Transform::from_translation((0.0, 0.0, z)),
            ..anchoring
        },
    );
    item
}

/// Returns the geometry of a window that shows the origin of both spaces at its center, where one
/// unit is one pixel.
fn render_geometry() -> RenderGeometry {
    RenderGeometry::new(SizePx::new(1000, 700), PixelCamera::default())
}

/// Returns the surface pixel that shows the point `x` right of and 5 below the origin.
fn surface_point(x: f64) -> Point {
    Point::new(500.0 + x, 355.0)
}

fn item_hit_at(x: f64) -> Option<LayoutItemRef> {
    hit_test::<()>(&render_geometry(), surface_point(x)).map(|hit| hit.item)
}

/// Returns the z of a plane that a ray meets `t` later than the plane at z 0.
fn z_behind(t: f64) -> f64 {
    let ray = render_geometry().camera_ray(surface_point(5.0));
    let ray = ray.expect("The surface is not empty");
    let t_at = |z: f64| {
        let model = Transform::from_translation((0.0, 0.0, z));
        let bounds = Bounds3::new((-1e3, -1e3, 0.0), (1e3, 1e3, 0.0));
        let hit = ray.intersect_model_box(model, bounds, LocationSpace::World);
        hit.expect("The plane is hit").t
    };
    -100.0 * t / (t_at(-100.0) - t_at(0.0))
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
    // Only the tree reads the key, but its debug form names the slot, such as `(3v1)` for slot 3.
    let key = format!("{item:?}");
    let slot = key.rsplit('(').next().and_then(|key| key.split('v').next());
    slot.and_then(|slot| slot.parse().ok())
        .expect("The debug form of a key names its slot")
}

/// Runs layout in an animating transaction and returns the scene changes the run sent.
fn lay_out_animating() -> Vec<SceneChange> {
    lay_out_resizing().1
}

/// Runs layout in an animating transaction and returns the items the run resized, which no size
/// walk took, and the scene changes it sent.
fn lay_out_resizing() -> (Resizes, Vec<SceneChange>) {
    take_scene_changes();
    in_transaction(lay_out_once)
}

/// Runs layout once, without a size walk, so a test need not take the sizes it does not check.
fn lay_out_once() -> Resizes {
    let mut resizes = Resizes::default();
    with_tree(|tree| tree.lay_out(&mut resizes));
    resizes
}

/// Exits `control` in a transaction of its own and returns the scene changes it sent.
fn exit_animating(control: impl Control + Any + Send + Sync) -> Vec<SceneChange> {
    take_scene_changes();
    in_transaction(|| exit(control)).1
}

/// Advances the task's movements to `time`, as the desktop's task does for a display refresh, and
/// returns the scene changes of that refresh cycle.
fn refresh_at(time: Instant) -> Vec<SceneChange> {
    take_scene_changes();
    task_context::with_animation_and_movement(|animation, movements| {
        animation.upgrade_to_refresh_cycle(time);
        movements.apply_animations(animation.animation_time());
    });
    let frame = begin_frame();
    frame.submission::<SceneChange>().into_parts().0.release()
}

/// Runs `run` in an animating transaction. Returns its result and the scene changes the transaction
/// submits, as the change type `C` of the test's queue.
fn in_transaction<C, R>(run: impl FnOnce() -> R) -> (R, Vec<C>)
where
    C: From<SceneChange> + fmt::Debug + Send + 'static,
{
    let frame = begin_frame();
    let result = run();
    (result, frame.submission::<C>().into_parts().0.release())
}

/// Takes the scene changes the task queued so far.
fn take_scene_changes() -> Vec<SceneChange> {
    task_context::take_changes::<SceneChange>().release()
}

/// Applies `resize` and returns the animation mode of a modification queued meanwhile.
fn mode_applied_in(resize: Resize) -> AnimationMode {
    resize.apply(|_| current_mode())
}

/// Returns the animation mode a modification queued now would take.
fn current_mode() -> AnimationMode {
    task_context::animation_mode()
}

/// Returns a move along x by `x`.
fn translation(x: i32) -> Transform {
    Transform::from_translation((f64::from(x), 0.0, 0.0))
}

/// Returns the transforms and kinds of the location transitions of `location` in `changes`, in
/// their order, without those that show it at once.
fn transitions_of(changes: &[SceneChange], location: Id<Location>) -> Vec<(Transform, Kind)> {
    changes
        .iter()
        .filter_map(|change| transition(change, location))
        .filter_map(|(transform, kind)| {
            let kind = match kind {
                TransitionKind::AtOnce => return None,
                TransitionKind::Animate(_) => Kind::Animate,
                TransitionKind::Follow { .. } => Kind::Follow,
                TransitionKind::AnimateFrom { .. } => panic!("The run never animates from"),
            };
            Some((transform, kind))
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

/// Returns the space and the transform of each transition in `changes` that animates `location` to
/// alpha 0 under a space's root.
fn fade_outs_of(
    changes: &[SceneChange],
    location: Id<Location>,
) -> Vec<(LocationSpace, Transform)> {
    changes
        .iter()
        .filter_map(|change| match change {
            SceneChange::LocationTransition(LocationTransition {
                id,
                location: target,
                transform,
                kind: TransitionKind::Animate(_),
            }) if *id == location && target.alpha() == 0.0 => match target.parent {
                LocationParent::Root(space) => Some((space, *transform)),
                LocationParent::Location(_) => None,
            },
            _ => None,
        })
        .collect()
}

/// Returns the last value `changes` show `location` at without an animation.
fn shown_at_once(changes: &[SceneChange], location: Id<Location>) -> Option<Location> {
    changes.iter().rev().find_map(|change| match change {
        SceneChange::LocationTransition(LocationTransition {
            id,
            location: value,
            kind: TransitionKind::AtOnce,
            ..
        }) if *id == location => Some(*value),
        _ => None,
    })
}

/// Returns the last value `changes` create `transform` with or show its location at once with.
fn transform_value(changes: &[SceneChange], transform: Id<Transform>) -> Option<Transform> {
    changes.iter().rev().find_map(|change| match change {
        SceneChange::Transform(Change::Create(id, value)) if *id == transform => Some(*value),
        SceneChange::LocationTransition(LocationTransition {
            location,
            transform: value,
            kind: TransitionKind::AtOnce,
            ..
        }) if location.transform == transform => Some(*value),
        _ => None,
    })
}

/// Returns whether `change` ends `location`, because its control dropped.
fn ended(change: &SceneChange, location: Id<Location>) -> bool {
    matches!(
        change,
        SceneChange::Location(Change::Release(id)) if *id == location
    )
}

/// Returns whether `change` writes `location`, or updates any transform. A transform update does
/// not say which location refers to it, so it counts for every one.
fn names(change: &SceneChange, location: Id<Location>) -> bool {
    match change {
        SceneChange::Location(
            Change::Create(id, _) | Change::Update(id, _) | Change::Release(id),
        ) => *id == location,
        SceneChange::LocationTransition(transition) => transition.id == location,
        SceneChange::Transform(Change::Update(..)) => true,
        SceneChange::Transform(_) | SceneChange::Visual(_) => false,
    }
}
