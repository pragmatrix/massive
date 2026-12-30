use massive_applications::InstanceParameters;

use super::*;

/// An application that asks for more than the desktop supports must not end the other instances.
#[tokio::test]
async fn a_second_view_stops_only_its_instance() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let NestedSiblings {
            mut system,
            mut instance_manager,
            instance_a,
            instance_b,
        } = nested_siblings()?;
        deliver_view(&mut system, &mut instance_manager, instance_a)?;

        deliver_view(&mut system, &mut instance_manager, instance_a)?;

        assert!(!system.is_present(&instance_a));
        assert!(system.is_present(&instance_b));

        drop(frame);
        Ok(())
    })
    .await
}

/// An application may still be starting up when the user closes its instance.
#[tokio::test]
async fn a_view_created_after_its_instance_was_stopped_is_ignored() -> Result<()> {
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let (mut system, mut instance_manager, launcher) = fullscreen_system(CONFIG)?;
        let instance = start_instance(&mut system, &mut instance_manager, launcher, 0)?;
        run(
            &mut system,
            &mut instance_manager,
            DesktopCommand::StopInstance(instance),
        )?;

        deliver_view(&mut system, &mut instance_manager, instance)?;

        assert!(!system.is_present(&instance));

        drop(frame);
        Ok(())
    })
    .await
}

/// The parameters are those of the instance, which may differ from what the configuration has for
/// its launcher. They are meant for the primary application only (ADR 0014).
#[tokio::test]
async fn an_instance_inherits_the_parameters_of_its_origin_but_an_assistant_does_not() -> Result<()>
{
    with_desktop_context(async {
        let frame = massive_applications::begin_frame();
        let (mut system, mut instance_manager, launcher) = fullscreen_system(CONFIG)?;
        let origin = start_instance(&mut system, &mut instance_manager, launcher, 0)?;
        let parameters = InstanceParameters::from_iter([("command".into(), "top".into())]);
        system
            .aggregates
            .instances
            .get_mut(origin)
            .expect("the instance was started")
            .parameters = parameters.clone();

        let parameters_of_new = |kind| -> Result<InstanceParameters> {
            let changes = system.plan(
                StartInstance {
                    origin: InstanceOrigin::Instance(origin),
                    instance: uuid::Uuid::new_v4().into(),
                    root: None,
                    kind,
                    focus: FocusIntent::Follow,
                }
                .into(),
            )?;
            let presented = changes.iter().find_map(|change| match change {
                DesktopChange::PresentInstance(presentation) => {
                    Some(presentation.parameters.clone())
                }
                _ => None,
            });
            Ok(presented.expect("starting an instance presents it"))
        };
        assert_eq!(parameters_of_new(InstanceKind::Primary)?, parameters);
        assert_eq!(
            parameters_of_new(InstanceKind::Assistant)?,
            InstanceParameters::default()
        );

        drop(frame);
        Ok(())
    })
    .await
}
