//! Checks that nothing the desktop shows jumps, whichever commands interrupt each other's
//! animations (ADR 0050).

use std::collections::HashMap;
use std::fmt::Debug;
use std::time::Duration;

use massive_motion::Instant;
use massive_scene::{Id, Visual};

use super::rendered_scene::{RenderedScene, ShownRect};
use super::*;

/// Two frames that are almost no time apart show the same, also when a command comes between them
/// or an animation ends there. The commands and the times between them are random, but the same in
/// every run.
///
/// No command here focuses a project, because grouping a focused project twice in a row is a known
/// jump (ADR 0050, Followers).
#[tokio::test]
async fn nothing_jumps_when_commands_interrupt_animations() -> Result<()> {
    const CONFIGURATION: &str = r#"
        startup "/project/left"
        project project at="0,0" {
            launcher left at="0,0"
            launcher middle at="1,0"
            launcher right at="2,0"
        }
        launcher outside at="1,0"
    "#;
    // Estimates that keep the test at about two seconds. Without the lines that move the headers on
    // when slots get grouped, it fails in sequence 9.
    const SEQUENCES: u64 = 20;
    const COMMANDS_PER_SEQUENCE: usize = 12;
    const TICKS_PER_ANIMATION: u32 = 16;
    // More than an animation takes, so that some commands come after everything has settled.
    const MAX_TICKS_BETWEEN_COMMANDS: u64 = 20;

    for seed in 0..SEQUENCES {
        with_desktop_context(async {
            let mut random = Random(seed);
            let mut scene = RenderedScene::default();
            let frame = massive_applications::begin_frame();
            let (mut system, receiver) = system_from(CONFIGURATION);
            let mut instance_manager = instance_manager(&receiver);
            replay_boot(&mut system, &mut instance_manager)?;
            let launcher = system
                .aggregates
                .configuration
                .boot_launcher()
                .expect("the test configuration has a startup launcher");
            start_instance(&mut system, &mut instance_manager, launcher, 0)?;
            // Far ahead of the clock, because a frame in which nothing animates starts no earlier
            // than now.
            let mut time = task_context::animation_time() + Duration::from_secs(3600);
            scene.submit(&mut system, frame);

            let mut commands = Vec::new();
            for _ in 0..COMMANDS_PER_SEQUENCE {
                let ticks = 1 + random.below(MAX_TICKS_BETWEEN_COMMANDS);
                for tick in 1..=ticks {
                    time += structural_animation::PROFILE.duration / TICKS_PER_ANIMATION;
                    let frame = begin_frame_at(time - Duration::from_nanos(1));
                    scene.submit(&mut system, frame);
                    let before = scene.shown_rects();

                    let frame = begin_frame_at(time);
                    if tick == ticks {
                        let command = random_command(&mut random);
                        commands.push(format!("{command:?} after {ticks} ticks"));
                        let changes = system.plan(command)?;
                        system.transact(
                            changes,
                            &mut instance_manager,
                            TransactionEffectsMode::Normal,
                        )?;
                    }
                    scene.submit(&mut system, frame);
                    let jumps = jumps_between(&before, &scene.shown_rects());
                    assert!(
                        jumps.is_empty(),
                        "sequence {seed}, tick {tick} of {ticks} after {commands:#?}: {jumps:#?}"
                    );
                }
            }
            anyhow::Ok(())
        })
        .await?;
    }
    Ok(())
}

/// Begins a frame that shows the animations as they are at `time`.
fn begin_frame_at(time: Instant) -> massive_applications::Frame {
    task_context::with_animation_and_movement(|animation, movements| {
        animation.upgrade_to_refresh_cycle(time);
        movements.apply_animations(animation.animation_time());
    });
    massive_applications::begin_frame()
}

/// Returns a description of each rectangle that moves, changes its alpha, appears, or disappears
/// between `before` and `after`.
///
/// A rectangle may appear in the place of another one, as the header of the outer project does when
/// a project gets ungrouped.
fn jumps_between(
    before: &HashMap<Id<Visual>, ShownRect>,
    after: &HashMap<Id<Visual>, ShownRect>,
) -> Vec<String> {
    let appeared_or_changed = after.iter().filter_map(|(visual, after)| {
        let Some(before) = before.get(visual) else {
            let replaces_another = before.values().any(|before| before.has_place_of(after));
            return (after.is_visible() && !replaces_another)
                .then(|| format!("{after:?} appears at once"));
        };
        (!before.looks_like(after)).then(|| format!("{before:?} jumps to {after:?}"))
    });
    let disappeared = before
        .iter()
        .filter(|(visual, before)| before.is_visible() && !after.contains_key(visual))
        .map(|(_, before)| format!("{before:?} disappears at once"));
    appeared_or_changed.chain(disappeared).collect()
}

fn random_command(random: &mut Random) -> DesktopCommand {
    match random.below(6) {
        0 => DesktopCommand::ConfigureSelection(SelectionOperation::Group),
        1 => DesktopCommand::ConfigureSelection(SelectionOperation::Ungroup),
        2 => DesktopCommand::ToggleFullScreen,
        3 => DesktopCommand::ExtendSelection(Direction::Right),
        4 => DesktopCommand::Navigate(Direction::Left),
        _ => DesktopCommand::Navigate(Direction::Right),
    }
}

/// A source of random numbers that gives the same ones in every run, so that a failure can be
/// repeated.
///
/// The algorithm and its constants are SplitMix64.
#[derive(Debug)]
struct Random(u64);

impl Random {
    /// Returns the next number, which is less than `limit`.
    fn below(&mut self, limit: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (mixed ^ (mixed >> 31)) % limit
    }
}
