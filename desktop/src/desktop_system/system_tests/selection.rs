use euclid::vec2;

use super::lookups::width_of;
use super::*;

/// Two launchers booted side by side in the root project, `a` at column 0 and `b` at column 1,
/// with nothing focused yet.
struct TwoLaunchers {
    system: DesktopSystem,
    instance_manager: InstanceManager,
    a: LaunchProfileId,
    b: LaunchProfileId,
}

fn two_launchers() -> Result<TwoLaunchers> {
    let (system, instance_manager) = boot(
        r#"
            startup "/a"
            launcher a at="0,0"
            launcher b at="1,0"
        "#,
    )?;
    let a = system.aggregates.configuration.boot_launcher().unwrap();
    let Some(SlotContent::Launcher(b)) = system
        .aggregates
        .configuration
        .content_at((ProjectId::ROOT, SlotPosition::new(1, 0)))
    else {
        panic!("the second launcher sits right of the first");
    };
    Ok(TwoLaunchers {
        system,
        instance_manager,
        a,
        b,
    })
}

/// A system that has run the commands its configuration `config` boots with.
fn boot(config: &str) -> Result<(DesktopSystem, InstanceManager)> {
    let (mut system, receiver) = system_from(config);
    let mut instance_manager = instance_manager(&receiver);
    replay_boot(&mut system, &mut instance_manager)?;
    Ok((system, instance_manager))
}

fn focus(
    system: &mut DesktopSystem,
    instance_manager: &mut InstanceManager,
    target: DesktopTarget,
) -> Result<()> {
    system.transact(
        set_focus(Some(target), KeyboardFocusReason::InputTransition),
        instance_manager,
        TransactionEffectsMode::Setup,
    )?;
    Ok(())
}

fn extend(
    system: &mut DesktopSystem,
    instance_manager: &mut InstanceManager,
    direction: Direction,
) -> Result<()> {
    run(
        system,
        instance_manager,
        DesktopCommand::ExtendSelection(direction),
    )
}

/// Shift+Cmd+arrow from an instance moves the focus to its launcher, where the selection starts,
/// and the selection survives that focus change. A later focus change collapses it (ADR 0025).
#[tokio::test]
async fn extending_from_an_instance_starts_at_its_launcher_until_the_focus_moves() -> Result<()> {
    with_desktop_context(async {
        let TwoLaunchers {
            mut system,
            mut instance_manager,
            a,
            ..
        } = two_launchers()?;
        let instance = start_instance(&mut system, &mut instance_manager, a, 0)?;
        focus(
            &mut system,
            &mut instance_manager,
            DesktopTarget::Instance(instance),
        )?;
        let columns = |columns| Selection::from_diagonal(vec2(columns, 0));

        extend(&mut system, &mut instance_manager, Direction::Right)?;
        assert_eq!(
            system.keyboard_focus.focused(),
            Some(DesktopTarget::Launcher(a))
        );
        assert_eq!(system.selection, columns(1));

        // The selection ends at the last column of the matrix.
        extend(&mut system, &mut instance_manager, Direction::Right)?;
        assert_eq!(system.selection, columns(1));

        // Back at the zero offsets, only the focused slot is selected.
        extend(&mut system, &mut instance_manager, Direction::Left)?;
        assert_eq!(system.selection, columns(0));

        extend(&mut system, &mut instance_manager, Direction::Right)?;
        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::Navigate(Direction::Right),
        )?;
        assert_eq!(system.selection, columns(0));

        Ok(())
    })
    .await
}

/// With a selection beyond the focused slot, the outline covers the rectangle of the selected
/// slots: for two neighboring launchers, it is centered between them and wider than either.
#[tokio::test]
async fn the_outline_covers_the_selected_slots() -> Result<()> {
    with_desktop_context(async {
        let TwoLaunchers {
            mut system,
            mut instance_manager,
            a,
            b,
        } = two_launchers()?;
        focus(
            &mut system,
            &mut instance_manager,
            DesktopTarget::Launcher(a),
        )?;

        extend(&mut system, &mut instance_manager, Direction::Right)?;

        let outline = system.hover_outline().expect("the selection is outlined");
        let a = system.target_box(DesktopTarget::Launcher(a));
        let b = system.target_box(DesktopTarget::Launcher(b));
        let between = (a.bounds.transform.translate + b.bounds.transform.translate) * 0.5;
        assert!((outline.transform.translate - between).length() < 1e-6);
        assert!(outline.size.xy().width > width_of(a) + width_of(b));

        Ok(())
    })
    .await
}

/// The camera stays on the zoom level's framing while that shows the view of the selection's
/// camera, and once it does not, it frames both views together, so the view only grows
/// (ADR 0032). Four launchers in a row, framed at `Row`: the selection of the middle two leaves
/// room for the margins, and reaching the last launcher puts the right margin out of view.
#[tokio::test]
async fn the_camera_encloses_a_selection_beyond_the_view() -> Result<()> {
    with_desktop_context(async {
        let (mut system, mut instance_manager) = boot(
            r#"
                startup "/b"
                launcher a at="0,0"
                launcher b at="1,0"
                launcher c at="2,0"
                launcher d at="3,0"
            "#,
        )?;
        let b = system.aggregates.configuration.boot_launcher().unwrap();
        focus(
            &mut system,
            &mut instance_manager,
            DesktopTarget::Launcher(b),
        )?;
        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::Zoom(Zoom::Out),
        )?;
        assert_eq!(system.zoom_level, ZoomLevel::Row);
        let row_camera = system.desired_camera();

        extend(&mut system, &mut instance_manager, Direction::Right)?;
        assert_eq!(system.desired_camera(), row_camera);

        extend(&mut system, &mut instance_manager, Direction::Right)?;
        let camera = system.desired_camera().unwrap();
        let row_camera = row_camera.unwrap();
        assert!(camera.distance > row_camera.distance);
        assert!(camera.look_at.translate.x > row_camera.look_at.translate.x);

        Ok(())
    })
    .await
}

/// Cmd+G with a selection wraps all selected slots into one project at the selection's top-left
/// slot, keeping their arrangement. The focus stays, and the grouped slots stay selected around it,
/// so Cmd+Shift+G right away gives them back and selects them again (ADR 0026).
#[tokio::test]
async fn grouping_a_selection_and_ungrouping_it_selects_the_slots_again() -> Result<()> {
    with_desktop_context(async {
        let TwoLaunchers {
            mut system,
            mut instance_manager,
            a,
            b,
        } = two_launchers()?;
        let at = |column| SlotPosition::new(column, 0);
        // The focus sits right of the selection's top-left slot, so the grouped selection must
        // reach to the left of it.
        focus(
            &mut system,
            &mut instance_manager,
            DesktopTarget::Launcher(b),
        )?;
        extend(&mut system, &mut instance_manager, Direction::Left)?;

        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::ConfigureSelection(SelectionOperation::Group),
        )?;

        let configuration = &system.aggregates.configuration;
        let Some(SlotContent::Project(group)) = configuration.content_at((ProjectId::ROOT, at(0)))
        else {
            panic!("a project takes the selection's top-left slot");
        };
        assert_eq!(configuration.ordered_slots_of(ProjectId::ROOT).count(), 1);
        assert_eq!(
            configuration.slot_of_content(a),
            Some(ProjectSlot::new(group, at(0)))
        );
        assert_eq!(
            configuration.slot_of_content(b),
            Some(ProjectSlot::new(group, at(1)))
        );
        assert_eq!(
            system.keyboard_focus.focused(),
            Some(DesktopTarget::Launcher(b))
        );
        assert_eq!(system.selection, Selection::from_diagonal(vec2(-1, 0)));

        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::ConfigureSelection(SelectionOperation::Ungroup),
        )?;

        let configuration = &system.aggregates.configuration;
        assert_eq!(
            configuration.slot_of_content(a),
            Some(ProjectSlot::new(ProjectId::ROOT, at(0)))
        );
        assert_eq!(
            configuration.slot_of_content(b),
            Some(ProjectSlot::new(ProjectId::ROOT, at(1)))
        );
        assert_eq!(
            system.keyboard_focus.focused(),
            Some(DesktopTarget::Launcher(a))
        );
        assert_eq!(system.selection, Selection::from_diagonal(vec2(1, 0)));

        Ok(())
    })
    .await
}

/// Cmd+G on a lone focused project hands the focus to the new project. Cmd+Shift+G then undoes
/// the grouping instead of ungrouping the focused project, which would win over a selection that
/// is not extended (ADR 0026, ADR 0029).
#[tokio::test]
async fn grouping_a_lone_project_focuses_the_new_project_so_ungrouping_undoes_it() -> Result<()> {
    with_desktop_context(async {
        let (mut system, mut instance_manager) = boot(
            r#"
                startup "/p/a"
                project p at="0,0" {
                    launcher a at="0,0"
                }
            "#,
        )?;
        let Some(SlotContent::Project(p)) = root_content(&system, 0) else {
            panic!("the project sits in the root's first slot");
        };
        focus(
            &mut system,
            &mut instance_manager,
            DesktopTarget::Project(p),
        )?;

        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::ConfigureSelection(SelectionOperation::Group),
        )?;

        let Some(SlotContent::Project(group)) = root_content(&system, 0) else {
            panic!("the new project takes the grouped project's slot");
        };
        assert_eq!(
            system.keyboard_focus.focused(),
            Some(DesktopTarget::Project(group))
        );

        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::ConfigureSelection(SelectionOperation::Ungroup),
        )?;

        let configuration = &system.aggregates.configuration;
        assert_eq!(root_content(&system, 0), Some(SlotContent::Project(p)));
        assert!(configuration.project(group).is_none());
        assert_eq!(configuration.ordered_slots_of(p).count(), 1);

        Ok(())
    })
    .await
}

/// A selection set in the same transaction that adds a slot to its matrix is outlined after the
/// transaction's layout, so the outline finds the new slot measured.
#[tokio::test]
async fn the_outline_reads_a_slot_added_in_the_same_transaction() -> Result<()> {
    with_desktop_context(async {
        let TwoLaunchers {
            mut system,
            mut instance_manager,
            a,
            ..
        } = two_launchers()?;
        focus(
            &mut system,
            &mut instance_manager,
            DesktopTarget::Launcher(a),
        )?;

        // The selection comes after the added launcher, because the launcher takes the focus and
        // so collapses a selection set before it.
        let mut changes = system.plan(DesktopCommand::ConfigureSelection(
            SelectionOperation::AddLauncher,
        ))?;
        changes += system.plan(DesktopCommand::ExtendSelection(Direction::Right))?;
        system.transact(
            changes,
            &mut instance_manager,
            TransactionEffectsMode::Setup,
        )?;

        assert_ne!(system.selection, Selection::default());
        assert!(system.hover_outline().is_some());

        Ok(())
    })
    .await
}

/// Cmd+Shift+G from inside a project ungroups it once the selection covers all of its slots
/// (ADR 0029).
#[tokio::test]
async fn selecting_all_slots_of_a_project_ungroups_it() -> Result<()> {
    with_desktop_context(async {
        let TwoLaunchers {
            mut system,
            mut instance_manager,
            a,
            b,
        } = two_launchers()?;
        let at = |column| SlotPosition::new(column, 0);
        focus(
            &mut system,
            &mut instance_manager,
            DesktopTarget::Launcher(a),
        )?;
        extend(&mut system, &mut instance_manager, Direction::Right)?;
        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::ConfigureSelection(SelectionOperation::Group),
        )?;

        focus(
            &mut system,
            &mut instance_manager,
            DesktopTarget::Launcher(a),
        )?;
        extend(&mut system, &mut instance_manager, Direction::Right)?;
        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::ConfigureSelection(SelectionOperation::Ungroup),
        )?;

        let configuration = &system.aggregates.configuration;
        assert_eq!(
            configuration.slot_of_content(a),
            Some(ProjectSlot::new(ProjectId::ROOT, at(0)))
        );
        assert_eq!(
            configuration.slot_of_content(b),
            Some(ProjectSlot::new(ProjectId::ROOT, at(1)))
        );

        Ok(())
    })
    .await
}

/// The root project cannot be ungrouped, so an extended selection over all of its slots leaves
/// Cmd+Shift+G to the focused project (ADR 0029).
#[tokio::test]
async fn selecting_all_root_slots_ungroups_the_focused_project() -> Result<()> {
    with_desktop_context(async {
        let TwoLaunchers {
            mut system,
            mut instance_manager,
            a,
            ..
        } = two_launchers()?;
        focus(
            &mut system,
            &mut instance_manager,
            DesktopTarget::Launcher(a),
        )?;
        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::ConfigureSelection(SelectionOperation::Group),
        )?;
        let Some(ProjectSlot { project: group, .. }) =
            system.aggregates.configuration.slot_of_content(a)
        else {
            panic!("grouping keeps the launcher in a slot");
        };

        focus(
            &mut system,
            &mut instance_manager,
            DesktopTarget::Project(group),
        )?;
        extend(&mut system, &mut instance_manager, Direction::Right)?;
        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::ConfigureSelection(SelectionOperation::Ungroup),
        )?;

        assert_eq!(
            system.aggregates.configuration.slot_of_content(a),
            Some(ProjectSlot::new(ProjectId::ROOT, SlotPosition::new(0, 0)))
        );

        Ok(())
    })
    .await
}

/// Cmd+A from an instance passes the desktop's levels and leaves focus and selection alone, so the
/// application keeps it. From a launcher, the project whose matrix holds the launcher's slot
/// selects all of its slots around it, without moving the focus to a corner (ADR 0030).
#[tokio::test]
async fn cmd_a_selects_all_slots_around_a_launcher_but_not_from_an_instance() -> Result<()> {
    with_desktop_context(async {
        let TwoLaunchers {
            mut system,
            mut instance_manager,
            b,
            ..
        } = two_launchers()?;
        let instance = start_instance(&mut system, &mut instance_manager, b, 0)?;
        let cmd_a = KeyInput::new(
            Key::Character("a".into()),
            ElementState::Pressed,
            false,
            ModifiersState::SUPER,
        );
        let press_cmd_a = |system: &mut DesktopSystem, instance_manager: &mut InstanceManager| {
            let changes = system.deliver_key_along_focus_path(&cmd_a)?;
            system.transact(changes, instance_manager, TransactionEffectsMode::Setup)
        };

        focus(
            &mut system,
            &mut instance_manager,
            DesktopTarget::Instance(instance),
        )?;
        press_cmd_a(&mut system, &mut instance_manager)?;
        assert_eq!(
            system.keyboard_focus.focused(),
            Some(DesktopTarget::Instance(instance))
        );
        assert_eq!(system.selection, Selection::default());

        focus(
            &mut system,
            &mut instance_manager,
            DesktopTarget::Launcher(b),
        )?;
        press_cmd_a(&mut system, &mut instance_manager)?;
        assert_eq!(
            system.keyboard_focus.focused(),
            Some(DesktopTarget::Launcher(b))
        );
        assert_eq!(system.selection, Selection::from_diagonal(vec2(-1, 0)));

        Ok(())
    })
    .await
}

fn move_selection(
    system: &mut DesktopSystem,
    instance_manager: &mut InstanceManager,
    direction: Direction,
) -> Result<()> {
    run(
        system,
        instance_manager,
        DesktopCommand::ConfigureSelection(SelectionOperation::Move(direction)),
    )
}

/// The content at `column` of the root project's first row.
fn root_content(system: &DesktopSystem, column: u32) -> Option<SlotContent> {
    system
        .aggregates
        .configuration
        .content_at((ProjectId::ROOT, SlotPosition::new(column, 0)))
}

/// Moving a selection moves its slots as one block, and the launcher in front of it jumps to the
/// column the block leaves. The focus and the selection move with the block. At the matrix's last
/// column, the block stops, because a move never grows the matrix (ADR 0033).
#[tokio::test]
async fn a_moved_selection_takes_the_focus_and_the_selection_along() -> Result<()> {
    with_desktop_context(async {
        let (mut system, mut instance_manager) = boot(
            r#"
                startup "/a"
                launcher a at="0,0"
                launcher b at="1,0"
                launcher c at="2,0"
            "#,
        )?;
        let [a, b, c] = [0, 1, 2].map(|column| root_content(&system, column).unwrap());
        focus(&mut system, &mut instance_manager, a.target())?;
        extend(&mut system, &mut instance_manager, Direction::Right)?;
        let selection = system.selection;

        move_selection(&mut system, &mut instance_manager, Direction::Right)?;
        assert_eq!(
            [0, 1, 2].map(|column| root_content(&system, column)),
            [Some(c), Some(a), Some(b)]
        );
        assert_eq!(system.keyboard_focus.focused(), Some(a.target()));
        assert_eq!(system.selection, selection);

        move_selection(&mut system, &mut instance_manager, Direction::Right)?;
        assert_eq!(
            [0, 1, 2, 3].map(|column| root_content(&system, column)),
            [Some(c), Some(a), Some(b), None]
        );

        Ok(())
    })
    .await
}

/// Navigation remembers the focused slot's column across vertical steps. Moving the focused slot
/// to another column forgets it, so the next vertical step starts from the slot's new column.
#[tokio::test]
async fn moving_the_focused_slot_makes_navigation_forget_its_column() -> Result<()> {
    with_desktop_context(async {
        let (mut system, mut instance_manager) = boot(
            r#"
                startup "/a"
                launcher a at="0,0"
                launcher b at="1,0"
                launcher c at="0,1"
                launcher d at="1,1"
            "#,
        )?;
        let [a, b] = [0, 1].map(|column| root_content(&system, column).unwrap());
        focus(&mut system, &mut instance_manager, a.target())?;
        let navigate = |system: &mut DesktopSystem, manager: &mut InstanceManager, direction| {
            run(system, manager, DesktopCommand::Navigate(direction))
        };

        // The step down remembers column 0, and the move takes `c` to column 1.
        navigate(&mut system, &mut instance_manager, Direction::Down)?;
        move_selection(&mut system, &mut instance_manager, Direction::Right)?;
        navigate(&mut system, &mut instance_manager, Direction::Up)?;

        assert_eq!(system.keyboard_focus.focused(), Some(b.target()));

        Ok(())
    })
    .await
}

/// A project lays out the columns of its widest sibling, so a selected block moves into those
/// columns although nothing is assigned there, but not beyond them. The selection extends into
/// them too, and the outline covers them (ADR 0035).
#[tokio::test]
async fn a_selection_reaches_the_columns_a_wider_sibling_shares() -> Result<()> {
    with_desktop_context(async {
        let (mut system, mut instance_manager) = boot(
            r#"
                startup "/narrow/n"
                project wide at="0,0" {
                    launcher w0 at="0,0"
                    launcher w1 at="1,0"
                    launcher w2 at="2,0"
                }
                project narrow at="1,0" {
                    launcher n at="0,0"
                }
            "#,
        )?;
        let Some(SlotContent::Project(narrow)) = root_content(&system, 1) else {
            panic!("the narrow project sits in the root's second column");
        };
        let narrow_content = |system: &DesktopSystem, column| {
            system
                .aggregates
                .configuration
                .content_at((narrow, SlotPosition::new(column, 0)))
        };
        let n = narrow_content(&system, 0).expect("the narrow project holds a launcher");
        focus(&mut system, &mut instance_manager, n.target())?;

        for _ in 0..3 {
            move_selection(&mut system, &mut instance_manager, Direction::Right)?;
        }
        assert_eq!(
            [0, 1, 2].map(|column| narrow_content(&system, column)),
            [None, None, Some(n)]
        );

        extend(&mut system, &mut instance_manager, Direction::Left)?;
        let SlotContent::Launcher(launcher) = n else {
            panic!("n is a launcher");
        };
        let slot = system.target_box(DesktopTarget::Launcher(launcher));
        let outline = system.hover_outline().expect("the selection is outlined");
        assert!(outline.size.xy().width > width_of(slot));

        Ok(())
    })
    .await
}
