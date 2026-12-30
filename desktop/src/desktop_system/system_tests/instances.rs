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
