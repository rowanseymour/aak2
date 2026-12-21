//! Driving the game as a person playing would, through [MCP](mcp):
//! pressing buttons and keys, clicking the map and looking at the screen. [`requests`] says what can be asked.
//!
//! Requests run in turn, each once the one before has finished: a
//! screenshot is on disk, and the screen a click or a key leads to is up.

mod camera;
mod gridded;
mod input;
mod interface;
mod look;
mod mcp;
mod overhead;
mod play;
mod remote;
mod requests;
mod schematic;
mod server;
mod turn;
mod wake;

#[cfg(test)]
pub(crate) use input::press;
pub(crate) use input::release;
use input::{Over, Refused, hold_over, mouse};
use interface::shot_taken;
use look::Said;
pub(crate) use mcp::{Game, tools};
pub(crate) use remote::Remote;
pub(crate) use server::{serve_http, serve_stdio};

use std::collections::{HashSet, VecDeque};
use std::sync::mpsc::Sender;

use serde_json::Value;

use bevy::prelude::*;
use bevy::time::Real;

use crate::{Orders, Screen};

/// Lines of what's been said kept, for tests to read.
const SCROLLBACK: usize = 200;
/// Frames a click or a key is given to change the screen, and what it
/// changes to to be laid out, or a selection to be told to the match.
const SETTLE_FRAMES: u32 = 3;
/// Seconds a screenshot is waited for, a window that isn't being drawn
/// never giving one.
const SHOT_WAIT: f64 = 60.0;
/// Seconds a hurried scripted scene is waited for, one that never ends
/// holding up what follows for good otherwise.
const SCENE_WAIT: f64 = 300.0;

pub struct DrivePlugin;

impl Plugin for DrivePlugin {
    fn build(&self, app: &mut App) {
        use crate::PerMatch;
        app.init_resource::<Driver>()
            .init_per_match::<crate::pointing::Placed>()
            .init_per_match::<crate::pointing::Named>()
            .init_per_match::<input::OnMinimap>()
            .init_resource::<Said>()
            .init_resource::<Over>()
            .add_systems(OnExit(Screen::Match), |mut said: ResMut<Said>| {
                *said = Said::default();
            })
            .add_systems(PostUpdate, look::hear.run_if(in_state(Screen::Match)))
            .add_observer(shot_taken)
            .add_systems(
                PreUpdate,
                (
                    hold_over.after(bevy::picking::PickingSystems::Hover),
                    input::hold_on_minimap.after(bevy::ui::UiSystems::Focus),
                ),
            )
            .add_systems(Startup, |mut driver: ResMut<Driver>| {
                // The first screen isn't laid out yet.
                driver.settling = SETTLE_FRAMES;
            })
            .add_systems(Update, (run, overhead::shoot));
    }
}

/// Whether everything asked over MCP has run, if anything is.
pub fn idle(driver: Option<Res<Driver>>) -> bool {
    driver.is_none_or(|d| d.queued.is_empty() && !d.waiting())
}

/// What's asked of the game over MCP, run in turn.
#[derive(Resource, Default)]
pub struct Driver {
    /// What it has said, oldest first.
    lines: VecDeque<String>,
    /// What's left to run, in order.
    queued: VecDeque<Step>,
    /// How the request running went, for replying with
    /// once the screen has settled.
    driven: Option<remote::Answer>,
    /// Screenshots asked for and not yet saved, which the next request
    /// waits for.
    shots: usize,
    /// When, on the clock that never pauses, the last was asked for.
    shot_asked: f64,
    /// Frames the next request waits for the screen to settle.
    settling: u32,
    /// Keys a click or a key holds down, to let go of.
    held: Vec<KeyCode>,
    /// The mouse button a click holds down, to let go of.
    held_mouse: Option<MouseButton>,
    /// A click given once the screen has settled.
    click: Option<interface::Click>,
    /// Where across the minimap the click held down is dragged to before
    /// it's let go.
    dragged: Option<Vec2>,
    /// When, on the clock that never pauses, `skip_scene` began waiting
    /// for the scripted scene to end.
    scene_since: Option<f64>,
    /// Whether a pause was asked for during a scripted scene, which takes
    /// none, so the match is to be paused once it ends.
    pause_due: bool,
    /// The match being played on until something needs the player.
    playing: Option<wake::PlayingOn>,
    /// Whether playing on plays the match itself, paused, rather than
    /// watching it play in real time.
    stepping: bool,
    /// The player's things losing health when play last stopped, by id.
    losing: HashSet<u32>,
}

impl Driver {
    fn say(&mut self, text: &str) {
        for line in text.lines() {
            info!("drive: {line}");
            self.lines.push_back(line.to_string());
            if self.lines.len() > SCROLLBACK {
                self.lines.pop_front();
            }
        }
    }

    /// Whether it has something to run, or frames to let go by before the
    /// next, and isn't waiting on the clock, so nothing needs frames to
    /// take their time.
    pub(crate) fn busy(&self) -> bool {
        let clocked = self.scene_since.is_some();
        (self.playing.is_some() && self.stepping)
            || !clocked && (self.settling > 0 || self.click.is_some() || !self.queued.is_empty())
    }

    /// Whether what last ran is still at work.
    fn waiting(&self) -> bool {
        self.shots > 0
            || self.settling > 0
            || self.click.is_some()
            || self.scene_since.is_some()
            || self.playing.is_some()
    }
}

/// Has the next request wait for a picture asked for now to be saved, or
/// given up on.
fn awaiting_shot(world: &mut World) {
    let now = world.resource::<Time<Real>>().elapsed_secs_f64();
    let mut driver = world.resource_mut::<Driver>();
    driver.shots += 1;
    driver.shot_asked = now;
}

/// Something to run.
enum Step {
    /// A request over MCP, with where its answer goes.
    Drive(requests::Request, Sender<remote::Answer>),
    /// Answers a request, once what it did has settled.
    Reply(Sender<remote::Answer>),
}

/// Runs what's been queued.
pub(crate) fn run(world: &mut World) {
    if let Some(remote) = world.get_resource::<Remote>() {
        let asked = remote.take();
        let mut driver = world.resource_mut::<Driver>();
        for (request, out) in asked {
            driver.queued.push_back(Step::Drive(request, out));
        }
    }
    // A frame after they went down, so they were seen held together. A
    // click is answered as its button comes up, so the keys held with it
    // stay down a frame longer.
    if let Some(across) = world.resource_mut::<Driver>().dragged.take() {
        world.resource_mut::<input::OnMinimap>().0 = Some(across);
    } else if let Some(button) = world.resource_mut::<Driver>().held_mouse.take() {
        mouse(world, button, bevy::input::ButtonState::Released);
    } else {
        let held = std::mem::take(&mut world.resource_mut::<Driver>().held);
        release(world, &held);
    }
    let now = world.resource::<Time<Real>>().elapsed_secs_f64();
    let loading = world
        .get_resource::<State<Screen>>()
        .is_some_and(|s| *s.get() == Screen::Loading)
        // A match its host has yet to begin is as good as still loading.
        || world.get_resource::<Orders>().is_some_and(Orders::waiting)
        || awaiting_play(world);
    let cutscene = interface::cutscene(world);
    if !cutscene && std::mem::take(&mut world.resource_mut::<Driver>().pause_due) {
        // A match left during its scene has nothing to pause.
        let _ = interface::game_pause(world, true);
    }
    let mut driver = world.resource_mut::<Driver>();
    let gave_up = driver
        .scene_since
        .is_some_and(|since| now - since > SCENE_WAIT);
    if !cutscene || gave_up {
        driver.scene_since = None;
    }
    if gave_up {
        driver.say("skip_scene: the scripted scene never ended");
        if let Some(driven) = &mut driver.driven {
            *driven = Err("the scripted scene never ended".into());
        }
    }
    if driver.shots > 0 && now - driver.shot_asked > SHOT_WAIT {
        driver.shots = 0;
        driver.say("screenshot: no frame came to save");
        if let Some(driven) = &mut driver.driven {
            *driven = Err("no frame came to save".into());
        }
    }
    // Nor while a map loads, when what most requests are about isn't
    // there, nor until the match's interface is laid out: only those about
    // what's on the screen, such as the connection dialog over the loading
    // screen.
    if loading {
        driver.settling = 0;
        run_queued(world, true);
        world.resource_mut::<Driver>().settling = SETTLE_FRAMES;
        return;
    }
    if driver.settling > 0 {
        driver.settling -= 1;
        return;
    }
    if let Some(click) = driver.click.take() {
        if let Err(e) = click.press(world) {
            world.resource_mut::<Driver>().driven = Some(Err(e));
        }
        return;
    }
    if driver.playing.is_some() {
        play_on(world);
        return;
    }
    run_queued(world, false);
}

/// Looks at the match being played on, replying once something needs the
/// player, and otherwise plays it on a slice if it's paused, or leaves it
/// playing in real time.
fn play_on(world: &mut World) {
    let mut driver = world.resource_mut::<Driver>();
    let mut playing = driver.playing.take().expect("playing on");
    // A match left while it played on has nothing left to look at.
    let in_match = (world.get_resource::<State<Screen>>())
        .is_some_and(|s| *s.get() == Screen::Match)
        && world.contains_resource::<crate::Sim>()
        && world.contains_resource::<crate::Local>();
    if !in_match {
        world.resource_mut::<Driver>().driven = Some(Err(Refused::NotInMatch));
        return;
    }
    let looked = playing.look(world);
    let paused = world.get_resource::<Orders>().is_some_and(Orders::pausing);
    world.resource_mut::<Driver>().stepping = paused;
    let played = match looked {
        Ok(None) if paused => {
            let before = world.resource::<crate::Sim>().0.time;
            let slice = wake::SLICE.min(playing.left(world));
            match play::play_for(world, slice) {
                Ok(time) if time > before => Ok(None),
                Ok(time) => Err(format!("the match stopped moving at {time:.1}").into()),
                Err(e) => Err(e.into()),
            }
        }
        looked => looked,
    };
    let mut driver = world.resource_mut::<Driver>();
    match played {
        Ok(None) => driver.playing = Some(playing),
        Ok(Some(played)) => {
            driver.losing = std::mem::take(&mut playing.losing);
            driver.driven = Some(Ok(requests::data(&played)));
        }
        Err(e) => driver.driven = Some(Err(e)),
    }
}

/// Runs what's queued until something's waited for, or while `loading`
/// only what [runs while loading](runs_while_loading).
fn run_queued(world: &mut World, loading: bool) {
    while !world.resource::<Driver>().waiting() {
        let mut driver = world.resource_mut::<Driver>();
        if loading && !driver.queued.front().is_some_and(runs_while_loading) {
            break;
        }
        let Some(step) = driver.queued.pop_front() else {
            break;
        };
        match step {
            Step::Drive(request, out) => {
                info!("drive: {request:?}");
                driver.queued.push_front(Step::Reply(out));
                let driven = requests::run(world, request);
                world.resource_mut::<Driver>().driven = Some(driven);
            }
            Step::Reply(out) => {
                let replied = driver.driven.take().unwrap_or(Ok(Value::Null));
                let _ = out.send(replied);
            }
        }
    }
}

/// Whether `step` is only about what's on the screen, so runs while a
/// match loads.
fn runs_while_loading(step: &Step) -> bool {
    match step {
        Step::Drive(request, _) => request.on_screen(),
        Step::Reply(_) => true,
    }
}

/// Whether a loading screen is still up over a match that's yet to play
/// its first tick.
fn awaiting_play(world: &mut World) -> bool {
    let mut awaiting = world.query_filtered::<(), With<crate::loading::AwaitingPlay>>();
    awaiting.iter(world).next().is_some()
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;

    use bevy::input::ButtonState;
    use bevy::input::keyboard::KeyboardInput;
    use tgrender::shot::Taken;

    use super::*;

    #[test]
    fn busy_with_work_to_run_but_not_while_waiting_on_the_clock() {
        let mut driver = Driver::default();
        assert!(!driver.busy());
        driver.settling = 1;
        assert!(driver.busy());
        driver.settling = 0;
        driver.queued.push_back(Step::Reply(channel().0));
        assert!(driver.busy());
        driver.scene_since = Some(1.0);
        assert!(!driver.busy());
    }

    /// A world requests can run in, and what's been said since.
    fn driving() -> World {
        let mut world = World::new();
        world.init_resource::<Driver>();
        world.init_resource::<Time<Real>>();
        world.init_resource::<Messages<KeyboardInput>>();
        world.add_observer(shot_taken);
        world
    }

    /// Queues a request, for its answer.
    fn ask(world: &mut World, request: &str) -> Receiver<remote::Answer> {
        let (tx, rx) = channel();
        let request = requests::Request::read(serde_json::from_str(request).unwrap()).unwrap();
        let asked = Step::Drive(request, tx);
        world.resource_mut::<Driver>().queued.push_back(asked);
        rx
    }

    /// A request that's answered at once outside a match.
    const OUTCOME: &str = r#"{"request":"outcome"}"#;

    fn said(world: &World) -> Vec<&str> {
        let lines = world.resource::<Driver>().lines.iter();
        lines.map(String::as_str).collect()
    }

    fn pass(world: &mut World, seconds: f64) {
        let mut time = world.resource_mut::<Time<Real>>();
        time.advance_by(Duration::from_secs_f64(seconds));
    }

    #[test]
    fn a_key_is_let_go_and_the_screen_settles_before_the_next_request() {
        let mut world = driving();
        let _key = ask(&mut world, r#"{"request":"key","key":"esc"}"#);
        let after = ask(&mut world, OUTCOME);
        run(&mut world);
        for _ in 0..SETTLE_FRAMES {
            run(&mut world);
            assert!(after.try_recv().is_err(), "still settling");
        }
        run(&mut world);
        assert_eq!(after.try_recv().unwrap(), Err(Refused::NotInMatch));
        let mut keys = world.resource_mut::<Messages<KeyboardInput>>();
        let keys = keys.drain();
        let states: Vec<ButtonState> = keys.map(|k| k.state).collect();
        assert_eq!(states, [ButtonState::Pressed, ButtonState::Released]);
    }

    #[test]
    fn only_what_is_about_the_screen_runs_while_a_match_loads() {
        let mut world = driving();
        world.insert_resource(State::new(Screen::Loading));
        let pressed = ask(&mut world, r#"{"request":"press","button":"missing"}"#);
        let outcome = ask(&mut world, OUTCOME);
        run(&mut world);
        assert!(matches!(
            pressed.try_recv().unwrap(),
            Err(Refused::Missing { .. })
        ));
        assert!(outcome.try_recv().is_err(), "it's about the match");
    }

    #[test]
    fn a_request_is_replied_to_once_the_screen_has_settled() {
        let mut world = driving();
        let rx = ask(&mut world, r#"{"request":"key","key":"esc"}"#);
        for _ in 0..=SETTLE_FRAMES {
            run(&mut world);
            assert!(rx.try_recv().is_err(), "still settling");
        }
        run(&mut world);
        assert_eq!(rx.try_recv().unwrap(), Ok(Value::Null));
    }

    #[test]
    fn a_screenshot_holds_the_next_request_until_it_is_saved() {
        let mut world = driving();
        let shot = ask(&mut world, r#"{"request":"screenshot","file":"a.png"}"#);
        let after = ask(&mut world, OUTCOME);
        run(&mut world);
        run(&mut world);
        assert!(shot.try_recv().is_err(), "the file isn't written yet");
        world.trigger(Taken(Ok("a.png".into())));
        run(&mut world);
        assert_eq!(said(&world), ["saved a.png"]);
        assert_eq!(shot.try_recv().unwrap(), Ok(Value::Null));
        assert!(after.try_recv().is_ok());
    }

    #[test]
    fn a_screenshot_that_never_comes_is_given_up_on() {
        let mut world = driving();
        let shot = ask(&mut world, r#"{"request":"screenshot","file":"a.png"}"#);
        run(&mut world);
        pass(&mut world, SHOT_WAIT + 1.0);
        run(&mut world);
        assert_eq!(said(&world), ["screenshot: no frame came to save"]);
        assert_eq!(
            shot.try_recv().unwrap(),
            Err("no frame came to save".to_string().into())
        );
    }

    #[test]
    fn a_picture_is_waited_for_from_when_it_was_asked() {
        let mut world = driving();
        pass(&mut world, SHOT_WAIT + 1.0);
        awaiting_shot(&mut world);
        let after = ask(&mut world, OUTCOME);
        run(&mut world);
        assert!(after.try_recv().is_err(), "the picture isn't saved yet");
        assert!(said(&world).is_empty());
    }

    #[test]
    fn a_skipped_scene_holds_the_next_request_until_it_ends() {
        let mut world = driving();
        world.resource_mut::<Driver>().scene_since = Some(0.0);
        let mut sim = crate::orders::testing::fresh();
        sim.triggers.cutscene = true;
        world.insert_resource(crate::Sim(sim));
        let after = ask(&mut world, OUTCOME);
        run(&mut world);
        assert!(after.try_recv().is_err(), "the scene still plays");
        world.resource_mut::<crate::Sim>().0.triggers.cutscene = false;
        run(&mut world);
        assert!(after.try_recv().is_ok());
    }

    #[test]
    fn a_pause_asked_for_during_a_scene_comes_once_it_ends() {
        for (asked, paused) in [(vec![true], true), (vec![true, false], false)] {
            let mut world = driving();
            world.insert_resource(State::new(Screen::Match));
            let mut sim = crate::orders::testing::fresh();
            world.insert_resource(Orders::default());
            sim.triggers.cutscene = true;
            world.insert_resource(crate::Sim(sim));
            for pause in asked {
                interface::game_pause(&mut world, pause).unwrap();
            }
            run(&mut world);
            assert_eq!(world.resource::<Driver>().pause_due, paused);
            assert!(!world.resource::<Orders>().pausing(), "the scene plays");
            world.resource_mut::<crate::Sim>().0.triggers.cutscene = false;
            run(&mut world);
            assert_eq!(world.resource::<Orders>().pausing(), paused);
        }
    }
}
