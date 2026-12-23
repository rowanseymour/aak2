//! Keeps how long a match's frames and ticks take in a file, as `--perf`
//! asks, for finding what's slow once a run is over. [`PerfFile`] says
//! what's in it. Only what's played once the loading screen is down is
//! kept, since what it covers, such as compiling pipelines, can take far
//! longer than any frame of play.

use std::path::Path;

use bevy::prelude::*;
use tgsim::timings::{Frame, PerfFile};

use crate::loading::LoadingScreen;
use crate::orders::Orders;
use crate::{Screen, Sim};

/// The file being kept, and how many frames of a match it's had.
#[derive(Resource)]
pub(crate) struct Recording {
    file: PerfFile,
    frames: u64,
}

impl Recording {
    pub(crate) fn create(path: &Path) -> Result<Self, String> {
        let file = PerfFile::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Recording { file, frames: 0 })
    }
}

pub(crate) struct Perf;

impl Plugin for Perf {
    fn build(&self, app: &mut App) {
        let playing = || in_state(Screen::Match);
        let shown = || not(any_with_component::<LoadingScreen>);
        let recording = resource_exists::<Recording>;
        app.add_systems(
            First,
            start.run_if(recording).run_if(playing()).run_if(shown()),
        )
        .add_systems(
            Last,
            keep.run_if(recording).run_if(playing()).run_if(shown()),
        )
        .add_systems(
            OnExit(Screen::Match),
            flush.run_if(resource_exists::<Recording>),
        )
        // As the game exits too, rather than trusting what tears the app
        // down to drop the file.
        .add_systems(
            Last,
            flush
                .after(keep)
                .run_if(resource_exists::<Recording>)
                .run_if(on_message::<AppExit>),
        );
    }
}

/// Has each copy of the match here record its ticks, a copy that's new
/// since the last frame included.
fn start(mut sim: ResMut<Sim>, orders: Option<ResMut<Orders>>) {
    // Recording changes nothing anything shows.
    sim.bypass_change_detection().0.timings.recording = true;
    if let Some(host) = orders.and_then(|o| o.into_inner().host_timings()) {
        host.recording = true;
    }
}

/// Keeps the frame just played, and the ticks each copy played in it.
fn keep(
    mut commands: Commands,
    mut recording: ResMut<Recording>,
    mut sim: ResMut<Sim>,
    mut orders: Option<ResMut<Orders>>,
    real: Res<Time<Real>>,
) {
    let sim = &mut sim.bypass_change_detection().0;
    let mut host = (orders.as_mut()).and_then(|o| o.bypass_change_detection().host_timings());
    let game = sim.timings.take();
    let hosted = host.as_mut().map(|t| t.take()).unwrap_or_default();
    let recording = &mut *recording;
    recording.frames += 1;
    let frame = Frame {
        number: recording.frames,
        took: real.delta(),
        ticks: game.len(),
    };
    let file = &mut recording.file;
    match game.is_empty() && hosted.is_empty() {
        true => file.frame(&frame),
        false => {
            file.ticks("game", Some(&frame), &game);
            file.ticks("host", Some(&frame), &hosted);
        }
    }
    if let Err(e) = file.now_and_then() {
        error!("couldn't keep the perf file: {e}");
        commands.remove_resource::<Recording>();
        // With nothing to take them, ticks kept would only pile up.
        sim.timings.recording = false;
        if let Some(host) = host {
            host.recording = false;
        }
    }
}

/// Writes out what's been kept.
fn flush(mut commands: Commands, mut recording: ResMut<Recording>) {
    if let Err(e) = recording.file.flush() {
        error!("couldn't keep the perf file: {e}");
        commands.remove_resource::<Recording>();
    }
}

#[cfg(test)]
mod tests {
    use bevy::state::app::StatesPlugin;

    use super::*;

    #[test]
    fn a_match_keeps_a_line_for_each_tick_and_frame_without_one() {
        let path = std::env::temp_dir().join(format!("perf-{}.jsonl", std::process::id()));
        let mut app = App::new();
        app.add_plugins((StatesPlugin, Perf))
            .insert_state(Screen::Match)
            .insert_resource(Sim(crate::orders::testing::with_hq(1)))
            .insert_resource(Recording::create(&path).unwrap())
            .init_resource::<Time<Real>>()
            .add_systems(Update, |mut sim: ResMut<Sim>| {
                for _ in 0..2 {
                    sim.0.tick();
                }
            });
        app.update();
        app.world_mut()
            .resource_mut::<Recording>()
            .file
            .flush()
            .unwrap();
        let kept = std::fs::read_to_string(&path).unwrap();
        _ = std::fs::remove_file(&path);
        let lines: Vec<_> = kept.lines().collect();
        assert_eq!(lines.len(), 2, "{kept}");
        assert!(lines[0].starts_with(r#"{"frame":1,"#), "{kept}");
        assert!(
            lines[1].contains(r#""frame_ticks":2,"copy":"game","steps":2,"#),
            "{kept}"
        );
        assert!(lines[1].contains(r#""parts":{"#), "{kept}");
    }

    #[test]
    fn the_last_ticks_are_written_out_as_the_game_exits() {
        let path = std::env::temp_dir().join(format!("perf-exit-{}.jsonl", std::process::id()));
        let mut app = App::new();
        app.add_plugins((StatesPlugin, Perf))
            .insert_state(Screen::Match)
            .insert_resource(Sim(crate::orders::testing::with_hq(1)))
            .insert_resource(Recording::create(&path).unwrap())
            .init_resource::<Time<Real>>()
            .add_systems(Update, |mut sim: ResMut<Sim>| sim.0.tick());
        app.update();
        app.world_mut().write_message(AppExit::Success);
        app.update();
        // Read with the app still holding the file.
        let kept = std::fs::read_to_string(&path).unwrap();
        _ = std::fs::remove_file(&path);
        assert_eq!(kept.lines().count(), 2, "{kept}");
    }

    #[test]
    fn nothing_is_kept_while_the_loading_screen_is_up() {
        let path = std::env::temp_dir().join(format!("perf-up-{}.jsonl", std::process::id()));
        let mut app = App::new();
        app.add_plugins((StatesPlugin, Perf))
            .insert_state(Screen::Match)
            .insert_resource(Sim(crate::orders::testing::with_hq(1)))
            .insert_resource(Recording::create(&path).unwrap())
            .init_resource::<Time<Real>>()
            .add_systems(Update, |mut sim: ResMut<Sim>| sim.0.tick());
        let screen = app.world_mut().spawn(LoadingScreen).id();
        app.update();
        app.world_mut().despawn(screen);
        app.update();
        app.world_mut()
            .resource_mut::<Recording>()
            .file
            .flush()
            .unwrap();
        let kept = std::fs::read_to_string(&path).unwrap();
        _ = std::fs::remove_file(&path);
        let lines: Vec<_> = kept.lines().collect();
        assert_eq!(lines.len(), 1, "{kept}");
        assert!(lines[0].contains(r#""steps":2,"#), "{kept}");
    }
}
