//! Stepping the sim: the orders carried out each tick, and the ticks
//! held back until the match is shown or a host elsewhere has sent them,
//! or caught up on when they come late.

use std::time::{Duration, Instant};

use bevy::app::{RunFixedMainLoop, RunFixedMainLoopSystems};
use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use tgsim::{State, World};

use crate::orders::Orders;
use crate::{Screen, Selection, Sim, messages};

/// Says which of the orders carried out were refused.
pub(crate) fn log_refused(refused: Vec<(u32, tgsim::Refused)>) {
    for (player, e) in refused {
        info!("player {player}'s order refused: {e:?}");
    }
}

/// Carries out orders as soon as they're given, ticking or not, so that
/// what shows them sees them taken up.
pub(crate) fn carry_out(mut sim: ResMut<Sim>, mut orders: ResMut<Orders>) {
    // Those given this frame as one group go together.
    orders.send_gathered();
    log_refused(changing(&mut sim, &mut orders, Orders::carry_out));
}

/// Has `play` change the sim, marking it changed only if a tick or an
/// action was played: this runs every frame, and what's drawn from the sim
/// skips its work on a frame it hasn't changed.
fn changing<T>(
    sim: &mut ResMut<Sim>,
    orders: &mut Orders,
    play: impl FnOnce(&mut Orders, &mut World) -> T,
) -> T {
    let played = |orders: &Orders, world: &World| (world.steps, orders.record().given.len());
    let world = &mut sim.bypass_change_detection().0;
    let before = played(orders, world);
    let out = play(orders, world);
    if played(orders, &sim.0) != before {
        sim.set_changed();
    }
    out
}

/// The match has been drawn once, so the sim may step: its first tick
/// comes a tick of game time after that frame, however long the frame took.
#[derive(Resource)]
pub(crate) struct Shown;

/// Tells who goes and what's said in a match, from when it starts loading:
/// a game joined to a match hosted elsewhere keeps in touch with its host
/// while the match loads, as it does once the match is played.
pub(crate) struct InTouch;

/// What [`InTouch`] tells, once the match has played what it's given.
#[derive(SystemSet, Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) struct Telling;

impl Plugin for InTouch {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (
                (|mut orders: ResMut<Orders>| orders.wait())
                    .run_if(in_state(Screen::Loading))
                    .run_if(resource_exists::<Orders>),
                messages::tell_leaving.run_if(resource_exists::<Orders>),
                messages::tell_computers.run_if(resource_exists::<Orders>),
                messages::relist,
            )
                .chain()
                .in_set(Telling)
                .run_if(in_state(Screen::Loading).or_else(in_state(Screen::Match))),
        );
    }
}

/// Holds the sim's ticks off until the match has been shown once.
pub(crate) struct HoldFirstTick;

impl Plugin for HoldFirstTick {
    fn build(&self, app: &mut App) {
        app.configure_sets(FixedUpdate, Ticks.run_if(resource_exists::<Shown>))
            .add_systems(
                Update,
                show_first
                    .run_if(in_state(Screen::Match))
                    .run_if(not(resource_exists::<Shown>)),
            )
            .add_systems(OnExit(Screen::Match), |mut commands: Commands| {
                commands.remove_resource::<Shown>()
            });
    }
}

/// Lets the sim step from the next frame, its first tick a tick's time
/// from now rather than after whatever time loading left over.
fn show_first(mut commands: Commands, mut fixed: ResMut<Time<Fixed>>) {
    let over = fixed.overstep();
    fixed.discard_overstep(over);
    commands.insert_resource(Shown);
}

/// Has every tick be played however late it comes
/// ([multiplayer](../../../docs/spec/multiplayer.toml#late-ticks)), where
/// Bevy's clock would leave out most of a long frame's.
pub(crate) struct LateTicks;

impl Plugin for LateTicks {
    fn build(&self, app: &mut App) {
        app.init_resource::<Late>().add_systems(
            RunFixedMainLoop,
            (
                catch_up.in_set(RunFixedMainLoopSystems::BeforeFixedMainLoop),
                rest.in_set(RunFixedMainLoopSystems::AfterFixedMainLoop),
            )
                .run_if(resource_exists::<Shown>),
        );
    }
}

/// How far behind the match is, beyond what the fixed clock holds, and how
/// long this frame may spend on catching up.
#[derive(Resource)]
pub(crate) struct Late {
    /// In real time, as it's made up for at the speed the match is played
    /// at by then
    /// ([multiplayer](../../../docs/spec/multiplayer.toml#step-game-time)).
    owed: Duration,
    /// The speed of the game time the fixed clock holds.
    speed: f64,
    /// When this frame's ticks have to stop for it to be drawn, if they do.
    until: Option<Instant>,
    /// When the last frame's ticks were done, and the rest of it began.
    rested: Option<Instant>,
    /// Since when every frame has had to leave ticks for the next.
    short: Option<Instant>,
    /// Whether the time the last frame took isn't the match's to make up.
    excused: bool,
}

impl Default for Late {
    fn default() -> Self {
        Late {
            owed: Duration::ZERO,
            speed: 1.0,
            until: None,
            rested: None,
            short: None,
            excused: false,
        }
    }
}

/// Has the time this frame takes not be made up for, as when it's gone on
/// playing the match itself, or on saving it.
pub(crate) fn excuse(world: &mut bevy::ecs::world::World) {
    if let Some(mut late) = world.get_resource_mut::<Late>() {
        late.excused = true;
    }
}

impl Late {
    /// Has the ticks still due be as many as the time they stand for comes
    /// to at `speed`, which the last tick may have changed.
    fn keep_to(&mut self, speed: f64, fixed: &mut Time<Fixed>) {
        let over = fixed.overstep();
        if speed != self.speed && over >= fixed.timestep() {
            fixed.discard_overstep(over);
            fixed.accumulate_overstep(over.mul_f64(speed / self.speed));
        }
        self.speed = speed;
    }

    /// Leaves the ticks still due for the next frame if this one has spent
    /// long enough on them, what's drawn staying where the last left it.
    fn put_off(&mut self, fixed: &mut Time<Fixed>) {
        let due = fixed.overstep() >= fixed.timestep();
        if due && self.until.is_some_and(|until| Instant::now() >= until) {
            let over = fixed.overstep();
            stand_still(fixed);
            self.owed += (over - fixed.overstep()).div_f64(self.speed);
        }
    }
}

/// How long a frame may spend on ticks after `rest` spent on all else: as
/// long as leaves a fifth of the time for the rest, over a tenth of a
/// second at most.
fn allowed(rest: Duration) -> Duration {
    (rest * 4).min(Duration::from_millis(80))
}

/// Leaves the rest of the frame to all else, noting whether the ticks due
/// were all played.
fn rest(mut late: ResMut<Late>, time: Res<Time<Virtual>>, orders: Option<ResMut<Orders>>) {
    let now = Instant::now();
    late.rested = Some(now);
    let caught_up = late.owed.is_zero() || time.is_paused();
    late.short = match caught_up {
        true => None,
        false => late.short.or(Some(now)),
    };
    if let Some(mut orders) = orders {
        let short = late.short.map_or(Duration::ZERO, |since| now - since);
        orders.bypass_change_detection().short_for(short);
    }
}

/// Gives the fixed clock the time the match is behind by, with what
/// Bevy's left out of a long frame.
fn catch_up(
    shown: Res<Shown>,
    mut late: ResMut<Late>,
    mut fixed: ResMut<Time<Fixed>>,
    time: Res<Time<Virtual>>,
    real: Res<Time<Real>>,
    pace: Option<Res<TimeUpdateStrategy>>,
) {
    // The frame that first showed the match isn't made up for.
    if shown.is_added() {
        *late = Late {
            excused: true,
            ..default()
        };
    }
    let excused = std::mem::take(&mut late.excused);
    if time.is_paused() {
        return;
    }
    late.speed = time.relative_speed_f64();
    if !excused {
        let kept = time.delta().div_f64(late.speed);
        late.owed += real.delta().saturating_sub(kept);
    }
    fixed.accumulate_overstep(std::mem::take(&mut late.owed).mul_f64(late.speed));
    // Frames of a set length play the same ticks however long they take.
    let clocked = pace.is_none_or(|p| matches!(*p, TimeUpdateStrategy::Automatic));
    let now = Instant::now();
    late.until = (late.rested)
        .filter(|_| clocked)
        .map(|rested| now + allowed(now - rested));
}

/// What advances the sim a tick.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Ticks;

pub(crate) fn step(
    mut sim: ResMut<Sim>,
    mut orders: ResMut<Orders>,
    mut selection: ResMut<Selection>,
    mut fixed: ResMut<Time<Fixed>>,
    mut late: ResMut<Late>,
) {
    let played = sim.0.steps;
    // Only a real change counts as one, as the display goes back from a
    // unit shown on its own when the selection changes.
    let mut now = selection.clone();
    changing(&mut sim, &mut orders, |orders, world| {
        step_world(world, orders, &mut now)
    });
    selection.set_if_neq(now);
    if sim.0.steps == played {
        // Its host not having said to play it, it's due again on the next
        // frame, and there's nothing to catch up on.
        late.owed = Duration::ZERO;
        stand_still(&mut fixed);
    } else {
        late.keep_to(orders.speed().into(), &mut fixed);
        late.put_off(&mut fixed);
    }
}

/// Leaves the next tick due on the next frame. Until it's played, what's
/// drawn between the last two ticks stays where the last left it
/// ([multiplayer](../../../docs/spec/multiplayer.toml#drawn-between-ticks)),
/// rather than starting out from the one before again.
fn stand_still(fixed: &mut Time<Fixed>) {
    let over = fixed.overstep();
    fixed.discard_overstep(over);
    // Short of a whole tick, which would be due within this frame.
    fixed.accumulate_overstep(fixed.timestep() - Duration::from_nanos(1));
}

/// Plays a tick of the game after carrying out the orders waiting,
/// dropping destroyed organizations from the selection. A packed building
/// selected on its own that unpacks hands the selection to the building,
/// and a building that packs to what it packed into.
pub(crate) fn step_world(sim: &mut World, orders: &mut Orders, selection: &mut Selection) {
    log_refused(orders.step(sim));
    follow(sim, selection);
}

/// Keeps `selection` to what's still there after a tick: a lone
/// organization that's unpacked hands it to its building, and a building
/// that's packed to what it packed into.
fn follow(sim: &World, selection: &mut Selection) {
    let unpacked = match selection.organizations() {
        &[r] => sim.organizations[r].unpacked_into,
        _ => None,
    };
    selection.retain_organizations(|&r| !sim.destroyed(r));
    if let (Some(b), Selection::Nothing) = (unpacked, &selection) {
        *selection = Selection::Building(b);
    }
    if let Selection::Building(b) = *selection
        && let State::Packed(_, r) = sim.buildings[b].state
    {
        *selection = Selection::Organizations(vec![r]);
    }
}

#[cfg(test)]
mod tests {
    use tgsim::TICK;

    use super::*;
    use crate::{orders, sound};

    #[test]
    fn the_selection_follows_a_building_unpacking_and_packing() {
        let mut sim = crate::orders::testing::fresh();
        let hq = tgmap::Building {
            id: 9,
            template: "hq".into(),
            owner: 1,
            position: [20.0, 20.0],
            facing: [0.0, -1.0],
            fighter: Default::default(),
            health: 1.0,
            zone: None,
            members: Vec::new(),
            obstacle: None,
            deploy: None,
            organization: None,
            awake: false,
            stockpile: 0.0,
            states: Vec::new(),
            uncommanded: false,
        };
        sim.add_buildings(&[hq]);
        // Unpacking, its units leave the map for the building.
        sim.organizations[0].unpacked_into = Some(0);
        let mut selection = Selection::Organizations(vec![0]);
        follow(&sim, &mut selection);
        assert_eq!(selection, Selection::Organizations(vec![0]), "still there");
        for u in sim.organizations[0].units.clone() {
            sim.units[u].died = Some(0.0);
        }
        follow(&sim, &mut selection);
        assert_eq!(selection, Selection::Building(0));
        sim.buildings[0].state = State::Packed(0.0, 1);
        follow(&sim, &mut selection);
        assert_eq!(selection, Selection::Organizations(vec![1]));
        // Others selected with it don't go to the building.
        sim.organizations[0].unpacked_into = Some(0);
        let mut selection = Selection::Organizations(vec![0, 1]);
        follow(&sim, &mut selection);
        assert_eq!(selection, Selection::Organizations(vec![1]));
    }

    #[test]
    fn a_tick_a_host_elsewhere_has_yet_to_send_stays_due_and_the_last_stays_drawn() {
        let (mut host, orders, sim) = orders::testing::joined(&[1]);
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(Sim(sim))
            .insert_resource(orders)
            .init_resource::<Selection>()
            .init_resource::<Late>()
            .insert_resource(Time::<Fixed>::from_seconds(TICK.into()))
            // Three frames to a tick and a bit.
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                Duration::from_secs_f32(TICK * 0.4),
            ))
            .add_systems(FixedUpdate, step);
        let drawn = |app: &App| {
            let ticks = app.world().resource::<Sim>().0.steps;
            (
                ticks,
                app.world().resource::<Time<Fixed>>().overstep_fraction(),
            )
        };
        // However long the host takes, what's drawn holds at the end of
        // the last tick played.
        for _ in 0..10 {
            app.update();
        }
        let (ticks, between) = drawn(&app);
        assert!(ticks == 0 && between > 0.99, "{between}");
        // The tick is played on the frame after it comes, and drawn from
        // its start.
        host.turn();
        app.update();
        let (ticks, between) = drawn(&app);
        assert!(ticks == 1 && between > 0.3 && between < 0.5, "{between}");
        // Two that come at once are both played as the next falls due.
        host.turn();
        host.turn();
        app.update();
        assert_eq!(drawn(&app).0, 1);
        app.update();
        assert_eq!(drawn(&app).0, 3);
    }

    /// A match of its own here, played in frames of `frame`.
    fn played(frame: Duration) -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, LateTicks))
            .insert_resource(Sim(orders::testing::fresh()))
            .init_resource::<Orders>()
            .init_resource::<Selection>()
            .insert_resource(Time::<Fixed>::from_seconds(TICK.into()))
            .insert_resource(TimeUpdateStrategy::ManualDuration(frame))
            .add_systems(FixedUpdate, step);
        // Bevy's first frame takes no time, and nor does the one shown.
        app.update();
        app.insert_resource(Shown);
        app
    }

    /// Has the match and its clock go at `speed`.
    fn speed_to(app: &mut App, speed: f32) {
        let world = app.world_mut();
        world.resource_scope(|world, mut orders: Mut<Orders>| {
            orders.act(tgsim::Action::Speed(speed));
            log_refused(orders.carry_out(&mut world.resource_mut::<Sim>().0));
        });
        (world.resource_mut::<Time<Virtual>>()).set_relative_speed(speed);
    }

    fn ticks(app: &App) -> u64 {
        app.world().resource::<Sim>().0.steps
    }

    #[test]
    fn a_long_frame_is_made_up_for_in_full() {
        let mut app = played(Duration::from_secs(2));
        app.update();
        let first = ticks(&app);
        assert!(first <= 4, "the frame that showed it: {first}");
        app.update();
        assert_eq!(ticks(&app) - first, 32);
        // Twice as many at twice the speed.
        speed_to(&mut app, 2.0);
        app.update();
        let before = ticks(&app);
        app.update();
        assert_eq!(ticks(&app) - before, 64);
        // None while paused, nor for a frame that's excused.
        app.world_mut().resource_mut::<Time<Virtual>>().pause();
        app.update();
        let before = ticks(&app);
        app.update();
        assert_eq!(ticks(&app), before);
        app.world_mut().resource_mut::<Time<Virtual>>().unpause();
        excuse(app.world_mut());
        app.update();
        assert!(ticks(&app) - before <= 4);
    }

    #[test]
    fn ticks_a_frame_has_no_time_for_are_put_off_not_lost() {
        let tick = Duration::from_secs_f32(TICK);
        let mut fixed = Time::<Fixed>::from_duration(tick);
        let mut late = Late::default();
        fixed.accumulate_overstep(tick * 5);
        late.put_off(&mut fixed);
        assert_eq!(fixed.overstep(), tick * 5, "nothing to stop for");
        late.until = Some(Instant::now());
        late.put_off(&mut fixed);
        // Drawn where the last tick left things, and none are due.
        assert!(fixed.overstep() < tick && fixed.overstep_fraction() > 0.99);
        assert_eq!(fixed.overstep() + late.owed, tick * 5);
        // With none due there's nothing to put off.
        let owed = late.owed;
        late.put_off(&mut fixed);
        assert_eq!(late.owed, owed);
    }

    #[test]
    fn what_is_late_is_made_up_for_at_the_speed_it_is_played_at() {
        let tick = Duration::from_secs_f32(TICK);
        let mut fixed = Time::<Fixed>::from_duration(tick);
        let mut late = Late {
            speed: 16.0,
            until: Some(Instant::now()),
            ..default()
        };
        // Due as a skipped scene ends, a sixteenth as many are left.
        fixed.accumulate_overstep(tick * 160);
        late.keep_to(1.0, &mut fixed);
        assert_eq!(fixed.overstep(), tick * 10);
        // And as many as that of those a scene still skipped puts off.
        late.speed = 16.0;
        late.put_off(&mut fixed);
        assert!(late.owed <= tick * 10 / 16, "{:?}", late.owed);
    }

    #[test]
    fn a_game_is_short_of_time_while_every_frame_leaves_ticks_for_the_next() {
        let mut app = App::new();
        app.init_resource::<Late>()
            .init_resource::<Time<Virtual>>()
            .add_systems(Update, rest);
        let mut short = |owed| {
            app.world_mut().resource_mut::<Late>().owed = owed;
            app.update();
            app.world().resource::<Late>().short
        };
        assert_eq!(short(Duration::ZERO), None);
        let since = short(Duration::from_secs(1));
        assert!(since.is_some());
        // From the first of them, however much is left.
        assert_eq!(short(Duration::from_secs(2)), since);
        assert_eq!(short(Duration::ZERO), None);
        app.world_mut().resource_mut::<Late>().owed = Duration::from_secs(1);
        app.world_mut().resource_mut::<Time<Virtual>>().pause();
        app.update();
        assert_eq!(app.world().resource::<Late>().short, None, "paused");
    }

    #[test]
    fn a_frame_keeps_a_fifth_of_its_time_from_ticks() {
        let ms = Duration::from_millis;
        assert_eq!(allowed(ms(5)), ms(20));
        assert_eq!(allowed(ms(20)), ms(80));
        assert_eq!(allowed(ms(3000)), ms(80));
    }

    #[test]
    fn the_sim_counts_as_changed_only_on_a_frame_that_plays_something() {
        #[derive(Resource, Default)]
        struct Changed(Vec<bool>);
        let (mut host, orders, sim) = orders::testing::joined(&[1]);
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(Sim(sim))
            .insert_resource(orders)
            .init_resource::<Selection>()
            .init_resource::<Late>()
            .init_resource::<Changed>()
            .insert_resource(Time::<Fixed>::from_seconds(TICK.into()))
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                Duration::from_secs_f32(TICK * 1.5),
            ))
            .add_systems(FixedUpdate, step)
            .add_systems(Update, carry_out)
            .add_systems(Last, |sim: Res<Sim>, mut changed: ResMut<Changed>| {
                changed.0.push(sim.is_changed())
            });
        let changed = |app: &mut App| {
            app.update();
            app.world_mut().resource_mut::<Changed>().0.pop().unwrap()
        };
        // New, then idle while the host says nothing.
        assert!(changed(&mut app));
        assert!(!changed(&mut app));
        assert!(!changed(&mut app));
        host.turn();
        assert!(changed(&mut app));
        assert!(!changed(&mut app));
        // An order between ticks, once the host has passed it on.
        let stop = tgsim::Command::Stop { organization: 0 };
        let order = tgsim::Action::Order {
            player: 1,
            command: stop,
        };
        app.world_mut().resource_mut::<Orders>().act(order);
        assert!(!changed(&mut app));
        host.relay();
        assert!(changed(&mut app));
        assert!(!changed(&mut app));
    }

    #[test]
    fn a_game_joined_elsewhere_hears_who_goes_and_what_is_said_while_it_loads() {
        let (mut host, mut orders, _) = orders::testing::joined(&[1]);
        let (link, _) = orders::testing::let_in(&mut host, &[2]);
        let mut other = tghost::Client::new(link);
        let clock = tghost::Clock::stopped();
        host.clock(clock.clone());
        orders.clock(clock.clone());
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
            .add_plugins(InTouch)
            .insert_state(Screen::Loading)
            .insert_resource(orders)
            .insert_resource(messages::testing::log())
            .init_resource::<crate::hud::Hud>()
            .insert_resource(sound::Sounds::of(Default::default(), &[]));
        app.update();
        other.say("hurry up".into()).unwrap();
        host.wait();
        drop(other);
        clock.pass(std::time::Duration::from_secs(1));
        host.wait();
        app.update();
        let log = app.world().resource::<messages::MessageLog>();
        assert_eq!(
            messages::testing::texts(log),
            ["Player Player 2 quit the game", "Player 2: hurry up"]
        );
    }

    #[test]
    fn the_sim_waits_for_the_match_to_be_shown() {
        #[derive(Resource, Default)]
        struct Stepped(u32);
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
            .add_plugins(HoldFirstTick)
            .insert_state(Screen::Loading)
            .init_resource::<Stepped>()
            .insert_resource(Time::<Fixed>::from_seconds(TICK.into()))
            // Every frame long enough for a tick.
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_secs_f32(TICK * 1.5),
            ))
            .add_systems(
                FixedUpdate,
                (|mut s: ResMut<Stepped>| s.0 += 1)
                    .in_set(Ticks)
                    .run_if(in_state(Screen::Match)),
            );
        app.update();
        app.update();
        app.world_mut()
            .resource_mut::<NextState<Screen>>()
            .set(Screen::Match);
        app.update();
        assert_eq!(app.world().resource::<Stepped>().0, 0, "first frame");
        app.update();
        assert!(app.world().resource::<Stepped>().0 > 0, "after it");
    }
}
