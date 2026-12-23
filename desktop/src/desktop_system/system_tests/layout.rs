use massive_applications::ViewChange;

use super::lookups::width_of;
use super::*;

const LONG_AND_SHORT_NAMES_CONFIG: &str = r#"
    startup "/a/shell-a"
    project a at="0,0" {
        launcher shell-a at="0,0"
    }
    project "a project name far wider than any slot" at="1,0" {
        launcher shell-b at="0,0"
    }
"#;

/// A project's header measures no width, so its name never changes the project's size, nor,
/// through the shared scale, its siblings' (ADR 0034).
#[tokio::test]
async fn a_project_name_does_not_change_the_project_size() -> Result<()> {
    with_desktop_context(async {
        let (mut system, receiver) = system_from(LONG_AND_SHORT_NAMES_CONFIG);
        let mut instance_manager = instance_manager(&receiver);
        for command in projects::to_commands(&system.aggregates.configuration) {
            run(&mut system, &mut instance_manager, command.into())?;
        }

        let sizes: Vec<_> = system
            .aggregates
            .configuration
            .ordered_slots_of(ProjectId::ROOT)
            .map(|(_, content)| match content {
                SlotContent::Project(project) => {
                    system
                        .target_box(FocusableTarget::Project(project))
                        .bounds
                        .size
                }
                SlotContent::Launcher(_) => panic!("the root holds only projects"),
            })
            .collect();
        assert_eq!(sizes.len(), 2);
        assert_eq!(sizes[0], sizes[1]);
        Ok(())
    })
    .await
}

const SIBLINGS_OF_DIFFERENT_SHAPES_CONFIG: &str = r#"
    project wide at="0,0" {
        launcher wide-0 at="0,0"
        launcher wide-1 at="1,0"
        launcher wide-2 at="2,0"
    }
    project narrow at="1,0" {
        launcher narrow-0 at="0,0"
    }
    project tall at="2,0" {
        launcher tall-0 at="0,0"
        launcher tall-1 at="0,1"
        launcher tall-2 at="0,2"
        launcher tall-3 at="0,3"
        launcher tall-4 at="0,4"
    }
"#;

/// Sibling projects lay out the columns of the widest one, so they are equally wide whatever
/// their own columns, and the tall project, which sets the shared scale, adds no width beyond
/// those columns. Clearing the wide project's last column narrows every sibling with it, because
/// the refreshed count measures their matrices again (ADR 0035).
#[tokio::test]
async fn sibling_projects_lay_out_the_columns_of_the_widest_one() -> Result<()> {
    with_desktop_context(async {
        let (mut system, receiver) = system_from(SIBLINGS_OF_DIFFERENT_SHAPES_CONFIG);
        let mut instance_manager = instance_manager(&receiver);
        for command in projects::to_commands(&system.aggregates.configuration) {
            run(&mut system, &mut instance_manager, command.into())?;
        }
        let projects: Vec<ProjectId> = system
            .aggregates
            .configuration
            .ordered_slots_of(ProjectId::ROOT)
            .map(|(_, content)| match content {
                SlotContent::Project(project) => project,
                SlotContent::Launcher(_) => panic!("the root holds only projects"),
            })
            .collect();
        let widths = |system: &DesktopSystem| -> Vec<f64> {
            projects
                .iter()
                .map(|&project| width_of(system.target_box(FocusableTarget::Project(project))))
                .collect()
        };

        let three_columns = widths(&system);
        assert!(three_columns.iter().all(|&width| width == three_columns[0]));

        run(
            &mut system,
            &mut instance_manager,
            ConfigurationCommand::ClearSlot {
                slot: ProjectSlot::new(projects[0], SlotPosition::new(2, 0)),
                shift: SlotShift::Keep,
                instances: RunningInstances::Refuse,
            }
            .into(),
        )?;

        let two_columns = widths(&system);
        assert!(two_columns.iter().all(|&width| width == two_columns[0]));
        assert!(two_columns[0] < three_columns[0]);
        Ok(())
    })
    .await
}

/// The title belongs to the view, so without the view the title bar shows only the launcher's name.
#[tokio::test]
async fn a_destroyed_view_takes_its_title_out_of_the_title_bar() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let (mut system, mut instance_manager, launcher) = fullscreen_system(CONFIG)?;
        let instance = start_instance(&mut system, &mut instance_manager, launcher, 0)?;
        let title_without_view = system.title_of(instance).to_string();
        deliver_view(&mut system, &mut instance_manager, instance)?;
        let view = system.view_of(instance).expect("the view was delivered");
        submit(
            &mut system,
            &mut instance_manager,
            instance,
            InstanceChange::View(view, ViewChange::SetTitle("notes".into())),
        )?;
        assert_ne!(system.title_of(instance), title_without_view);

        submit(
            &mut system,
            &mut instance_manager,
            instance,
            InstanceChange::DestroyView(view),
        )?;
        assert_eq!(system.title_of(instance), title_without_view);

        drop(frame.submission::<SceneChange>());
        Ok(())
    })
    .await
}
