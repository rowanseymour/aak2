//! What a match is given, orders above all, kept with the step each was
//! carried out on, so that another copy of the match given them on the same
//! steps plays out the same way.

use serde::{Deserialize, Serialize};
use tgdata::Id;

use crate::{Command, Refused, World};

/// How many times as fast a match can be played.
pub const SPEEDS: std::ops::RangeInclusive<f32> = 0.05..=16.0;

/// Steps between the hashes a [`Record`] keeps of its match.
const CHECK_EVERY: u64 = 16;

/// Something a match is given: the only ways it's changed besides playing
/// on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Action {
    /// A player's order.
    Order { player: u32, command: Command },
    /// Holds the match still, or lets it go on.
    Pause(bool),
    /// Has the match play this many times as fast; nothing unless it's
    /// one of [`SPEEDS`].
    Speed(f32),
    /// Hurries a scripted scene on, or stops hurrying it; nothing while
    /// none plays.
    Skip(bool),
    /// Has a side win, as [`World::win`].
    Win(u32),
    /// Has a side lose, as [`World::lose`].
    Lose(u32),
    /// Puts an organization on the map, as [`World::raise`].
    Raise {
        template: Id,
        owner: u32,
        at: [f32; 2],
        facing: [f32; 2],
    },
    /// Kills the organization at this index into [`World::organizations`]
    /// outright.
    Destroy(usize),
    /// Words from the person playing side `from`, or from one watching
    /// for none, to those `to` reaches.
    Chat {
        from: Option<u32>,
        to: Channel,
        words: String,
    },
    /// Has side `player` go by the name of the person playing it.
    Name { player: u32, name: String },
    /// Has the person who went by `was`, playing `players`, go by `name`
    /// instead, leaving their sides' names as they were. A client asks
    /// with only the name, and the host fills in the rest.
    Rename {
        players: Vec<u32>,
        was: String,
        name: String,
    },
    /// Has side `player`'s computer player go by `name`, its profile's.
    NameComputer { player: u32, name: String },
    /// Tells everyone what came of someone asking to pause or unpause.
    Pausing(Pausing),
    /// Has the person playing a side resign it, as [`World::resign`].
    Resign(u32),
    /// Has a new computer player going by `name`, playing by the profile
    /// called `by`, take a side over, as [`World::take_over`].
    TakeOver {
        player: u32,
        name: String,
        by: String,
    },
}

/// What came of a person asking to pause or unpause a match played
/// between machines, each naming a person by the first side they play.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Pausing {
    /// `by` paused the match.
    Paused { by: u32 },
    /// The votes towards unpausing it, where that takes a vote, as it's
    /// paused.
    Needed(Votes),
    /// `by`, who paused it, unpaused it.
    Unpaused { by: u32 },
    /// `by` voted to unpause it, or took their vote back.
    Voted { by: u32, cast: bool, votes: Votes },
    /// Enough voted, and it's unpaused.
    VotedOff,
    /// `by` asked to pause too soon after a pause of theirs was voted off.
    Refused { by: u32 },
}

/// How many are for unpausing a match, and how many it takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Votes {
    pub votes: u32,
    pub needed: u32,
}

/// The most characters a line of chat holds.
pub const CHAT_LONGEST: usize = 128;

/// Who chat is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Channel {
    /// Everyone, those watching too.
    All,
    /// The sender's side and its allies, or, from one watching, those
    /// watching.
    Team,
    /// The person playing this side alone.
    To(u32),
}

/// A match's pause and speed.
#[derive(Clone, Copy)]
struct Clock {
    paused: bool,
    speed: f32,
}

impl Action {
    /// Leaves `clock` as it has it. During a
    /// scripted scene, `film`, the speed and pausing are the scene's, and
    /// only unpausing is heard.
    fn set_clock(&self, clock: &mut Clock, film: Option<&Film>) {
        match (self, film) {
            (Action::Pause(false), _) => clock.paused = false,
            (Action::Pause(true), None) => clock.paused = true,
            (Action::Speed(speed), None) if SPEEDS.contains(speed) => clock.speed = *speed,
            (Action::Skip(skip), Some(film)) => {
                clock.speed = match skip {
                    true => film.fastest,
                    false => film.remembered,
                }
            }
            _ => {}
        }
    }

    /// Carries it out in `world`, which is all of it but for the pause
    /// and speed a match is played at.
    fn apply(self, world: &mut World) -> Result<(), (u32, Refused)> {
        match self {
            Action::Order { player, command } => {
                return world.apply(player, command).map_err(|e| (player, e));
            }
            Action::Pause(_) | Action::Speed(_) | Action::Skip(_) => {}
            Action::Win(player) => world.win(player),
            Action::Lose(player) => world.lose(player),
            Action::Raise {
                template,
                owner,
                at,
                facing,
            } => _ = world.raise(&template, owner, at, facing),
            Action::Destroy(organization) if organization < world.organizations.len() => {
                world.destroy(organization)
            }
            Action::Destroy(_) => {}
            Action::Chat { from, to, words } => {
                world.notices.push(crate::Notice::Chat { from, to, words })
            }
            Action::Name { player, name } if world.sides.player(player).is_some() => {
                world.sides.names.insert(player, name);
            }
            Action::Name { .. } => {}
            Action::Rename { players, was, name } => {
                for &player in &players {
                    world.sides.people.insert(player, name.clone());
                }
                (world.notices).push(crate::Notice::Renamed { players, was, name });
            }
            Action::NameComputer { player, name } if world.sides.player(player).is_some() => {
                world.sides.computers.insert(player, name);
            }
            Action::NameComputer { .. } => {}
            Action::Pausing(pausing) => world.notices.push(crate::Notice::Pausing(pausing)),
            Action::Resign(player) => world.resign(player),
            Action::TakeOver { player, name, by } => world.take_over(player, name, by),
        }
        Ok(())
    }
}

/// An action as a match was given it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Given {
    /// The ticks the match had played when it was carried out.
    pub step: u64,
    pub action: Action,
}

/// What a match has been given and how it stood along the way: enough,
/// with how the match began, to play it out again and to tell whether
/// that went the same way.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// The ticks played.
    pub steps: u64,
    /// The actions carried out, in the order they were.
    pub given: Vec<Given>,
    /// [`World::hash`] after some of the steps, by the ticks played then.
    pub checks: Vec<(u64, u64)>,
}

/// A match played from a [`Record`] that stopped matching it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Diverged {
    /// The ticks played when its hash wasn't the record's.
    pub step: u64,
}

/// The actions waiting to be carried out in a match, the [`Record`] of
/// those that have been, and the pause and speed they've left it at.
#[derive(Debug, Clone)]
pub struct Schedule {
    waiting: Vec<Action>,
    record: Record,
    paused: bool,
    speed: f32,
    /// The scripted scene playing, if one is.
    film: Option<Film>,
}

/// A scripted scene as it plays: the speed it took over from, given back
/// as it ends, the speed it's hurried on at, and whether it is.
#[derive(Debug, Clone, Copy)]
struct Film {
    remembered: f32,
    fastest: f32,
    hurried: bool,
}

impl Default for Schedule {
    fn default() -> Self {
        Schedule {
            waiting: Vec::new(),
            record: Record::default(),
            paused: false,
            speed: 1.0,
            film: None,
        }
    }
}

impl Schedule {
    /// Queues `command` from `player`, unless the match would refuse it
    /// now.
    pub fn give(&mut self, world: &World, player: u32, command: Command) -> Result<(), Refused> {
        world.check(player, &command)?;
        self.act(Action::Order { player, command });
        Ok(())
    }

    /// Queues `action`.
    pub fn act(&mut self, action: Action) {
        self.waiting.push(action);
    }

    /// Whether the match is held still.
    pub fn paused(&self) -> bool {
        self.paused
    }

    /// As [`Schedule::paused`], once what's waiting is carried out.
    pub fn pausing(&self) -> bool {
        self.clock_once_carried_out().paused
    }

    /// How many times as fast the match is played.
    pub fn speed(&self) -> f32 {
        self.speed
    }

    /// As [`Schedule::speed`], once what's waiting is carried out.
    pub fn speeding(&self) -> f32 {
        self.clock_once_carried_out().speed
    }

    fn clock(&self) -> Clock {
        Clock {
            paused: self.paused,
            speed: self.speed,
        }
    }

    fn clock_once_carried_out(&self) -> Clock {
        let mut clock = self.clock();
        let film = self.film.as_ref();
        self.waiting
            .iter()
            .for_each(|a| a.set_clock(&mut clock, film));
        clock
    }

    /// Whether a scripted scene is being hurried on.
    pub fn skipping(&self) -> bool {
        self.film.is_some_and(|f| f.hurried)
    }

    /// Plays scripted scenes at normal speed as the match switches them
    /// on, and gives the speed back as it switches them off. Then takes
    /// up the speed a trigger set, if one did.
    fn follow_film(&mut self, world: &mut World) {
        match (self.film, world.triggers.cutscene) {
            (None, true) => {
                self.film = Some(Film {
                    remembered: self.speed,
                    fastest: world.rules.film_speed,
                    hurried: false,
                });
                self.speed = 1.0;
            }
            (Some(film), false) => {
                self.speed = film.remembered;
                self.film = None;
            }
            _ => {}
        }
        if let Some(asked) = world.triggers.speed.take() {
            let [slowest, fastest] = world.rules.game_speeds;
            let fastest = match self.film {
                Some(_) => world.rules.film_speed,
                None => fastest,
            };
            self.speed = asked.clamp(slowest, fastest.max(slowest));
            if self.film.is_none() {
                world.notices.push(crate::Notice::Speed(self.speed));
            }
        }
    }

    /// Carries out every action waiting, returning the orders refused.
    /// Checked when given, they're only refused where one before them
    /// changed things, such as a building told to pack and then to
    /// commission. Carried out between two ticks, actions are recorded as
    /// though just before the second, which comes to the same.
    pub fn carry_out(&mut self, world: &mut World) -> Vec<(u32, Refused)> {
        let mut refused = Vec::new();
        for action in self.waiting.drain(..) {
            let mut clock = Clock {
                paused: self.paused,
                speed: self.speed,
            };
            action.set_clock(&mut clock, self.film.as_ref());
            // A scene's own speed isn't told.
            if clock.speed != self.speed && self.film.is_none() {
                world.notices.push(crate::Notice::Speed(clock.speed));
            }
            (self.paused, self.speed) = (clock.paused, clock.speed);
            if let (Action::Skip(skip), Some(film)) = (&action, &mut self.film) {
                film.hurried = *skip;
            }
            let step = world.steps;
            self.record.given.push(Given {
                step,
                action: action.clone(),
            });
            refused.extend(action.apply(world).err());
        }
        refused
    }

    /// Carries out the actions waiting and plays a tick, returning the
    /// orders refused.
    pub fn step(&mut self, world: &mut World) -> Vec<(u32, Refused)> {
        let refused = self.carry_out(world);
        world.tick();
        self.follow_film(world);
        self.record.steps = world.steps;
        if world.steps.is_multiple_of(CHECK_EVERY) {
            self.record.checks.push((world.steps, world.hash()));
        }
        refused
    }

    pub fn record(&self) -> &Record {
        &self.record
    }
}

impl Record {
    /// Plays `world`, a match as this one began, through what this one
    /// was given, stopping where it no longer stands as this one did: at
    /// once for one that has already been played.
    pub fn replay(&self, world: &mut World) -> Result<(), Diverged> {
        if world.steps != 0 {
            return Err(Diverged { step: world.steps });
        }
        // Played through a schedule of its own, for the pause and speed
        // the actions leave it at.
        let mut schedule = Schedule::default();
        let mut given = self.given.iter().peekable();
        let mut checks = self.checks.iter().peekable();
        let mut take = |schedule: &mut Schedule, steps: u64| {
            while let Some(g) = given.next_if(|g| g.step <= steps) {
                schedule.act(g.action.clone());
            }
        };
        while world.steps < self.steps {
            take(&mut schedule, world.steps);
            // Refused here as it was there.
            schedule.step(world);
            if let Some(&(step, hash)) = checks.next_if(|c| c.0 <= world.steps)
                && (step != world.steps || hash != world.hash())
            {
                return Err(Diverged { step: world.steps });
            }
        }
        // Those given since the last tick.
        take(&mut schedule, world.steps);
        schedule.carry_out(world);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::*;

    /// Has `s` step `w` on `n` times.
    fn steps(s: &mut Schedule, w: &mut World, n: usize) {
        for _ in 0..n {
            s.step(w);
        }
    }

    /// Five organizations of riflemen at war.
    fn fresh() -> World {
        let rifles = (0..5).map(|_| soldier(vec![rifle(12.0, 25.0)])).collect();
        let mut w = battle(&[1, 2, 3, 2, 1], rifles, at_war());
        // One out of the fight, to be given orders after.
        w.units[4].position = [38.0, 0.0];
        put_organization(&mut w, 4, [38.0, 0.0]);
        w
    }

    /// A match played for a minute, its sides given orders along the way.
    fn played() -> (World, Schedule) {
        let (mut w, mut s) = (fresh(), Schedule::default());
        let go = |organization, to| Command::Move {
            organization,
            to,
            facing: None,
        };
        s.give(&w, 1, go(0, [30.0, 30.0])).unwrap();
        steps(&mut s, &mut w, 30);
        s.give(&w, 3, go(2, [10.0, 50.0])).unwrap();
        s.give(&w, 2, go(3, [20.0, 20.0])).unwrap();
        // Carried out with the match held between two ticks.
        s.carry_out(&mut w);
        s.give(&w, 2, go(3, [25.0, 25.0])).unwrap();
        steps(&mut s, &mut w, 570);
        (w, s)
    }

    #[test]
    fn orders_are_recorded_with_the_step_they_were_carried_out_on() {
        let (w, s) = played();
        let record = s.record();
        assert_eq!(record.steps, w.steps);
        let by = |g: &Given| match g.action {
            Action::Order { player, .. } => player,
            _ => 0,
        };
        let given: Vec<_> = record.given.iter().map(|g| (g.step, by(g))).collect();
        assert_eq!(given, [(0, 1), (30, 3), (30, 2), (30, 2)]);
        assert_eq!(record.checks.len() as u64, w.steps / CHECK_EVERY);
    }

    #[test]
    fn a_record_plays_a_fresh_match_out_the_same_way() {
        let (w, s) = played();
        assert!(w.units.iter().any(|u| u.died.is_some()));
        let mut again = fresh();
        assert_eq!(s.record().replay(&mut again), Ok(()));
        assert_eq!((again.steps, again.hash()), (w.steps, w.hash()));
    }

    /// [multiplayer#simulation-ticks]: speed changes how often steps are
    /// played, not how long one is.
    ///
    /// [multiplayer#simulation-ticks]: ../../../docs/spec/multiplayer.toml
    #[test]
    fn each_step_is_as_long_at_any_speed() {
        let (mut w, mut s) = (fresh(), Schedule::default());
        for (i, speed) in [1.0, 4.0, 16.0, 0.25].into_iter().enumerate() {
            s.act(Action::Speed(speed));
            steps(&mut s, &mut w, 16);
            assert_eq!((s.speed(), w.time), (speed, 1.0 + i as f32));
        }
    }

    /// [movement#unit-in-the-way]: walking straight at each other, they
    /// come near enough to go round before they block each other. In steps
    /// a second long each one's would end on the other, too far off to.
    ///
    /// [movement#unit-in-the-way]: ../../../docs/spec/movement.toml
    #[test]
    fn soldiers_swap_places_however_fast_the_match_is_played() {
        let places = [[12.04, 12.04], [11.8, 14.69]];
        for speed in [1.0, 4.0, 16.0] {
            let men: Vec<_> = (places.iter().enumerate())
                .map(|(i, &at)| {
                    let mut m = member(10 + i as u32, at, 2.0);
                    m.shape = Some(tgdata::Shape::Circle { radius: 0.35 });
                    organization(1 + i as u32, "man", 7, m)
                })
                .collect();
            let land = tgmap::Pathing::uniform(20, tgmap::Domain::Land);
            let mut w = World::from_organizations(crate::Sides::default(), land, &men);
            let mut s = Schedule::default();
            s.act(Action::Speed(speed));
            // Both under way, so neither is one standing to go round.
            w.units[0].take(vec![places[1]], false);
            w.units[1].take(vec![places[0]], false);
            while w.time < 10.0 {
                s.step(&mut w);
            }
            for (u, to) in [(0, places[1]), (1, places[0])] {
                let at = w.units[u].position;
                assert!(crate::within(at, to, 0.5), "speed {speed}: {u} at {at:?}");
            }
        }
    }

    #[test]
    fn orders_given_since_the_last_tick_are_replayed_too() {
        let (mut w, mut s) = played();
        let to = [5.0, 5.0];
        let given = (0..w.organizations.len()).any(|organization| {
            let owner = w.organizations[organization].owner;
            s.give(
                &w,
                owner,
                Command::Move {
                    organization,
                    to,
                    facing: None,
                },
            )
            .is_ok()
        });
        assert!(given);
        let before = w.hash();
        s.carry_out(&mut w);
        assert_ne!(w.hash(), before);
        let mut again = fresh();
        assert_eq!(s.record().replay(&mut again), Ok(()));
        assert_eq!(again.hash(), w.hash());
    }

    #[test]
    fn a_match_that_was_given_something_else_is_caught_at_the_next_check() {
        let (_, s) = played();
        let mut record = s.record().clone();
        record.given.remove(1);
        let diverged = record.replay(&mut fresh()).unwrap_err();
        assert!(diverged.step > 30 && diverged.step < 600);
        assert!(diverged.step.is_multiple_of(CHECK_EVERY));
    }

    #[test]
    fn a_scripted_scene_plays_at_normal_speed_and_can_be_hurried() {
        let (mut w, mut s) = (fresh(), Schedule::default());
        s.act(Action::Speed(2.0));
        s.step(&mut w);
        w.triggers.cutscene = true;
        s.step(&mut w);
        assert_eq!(s.speed(), 1.0, "the scene's own speed");
        s.act(Action::Speed(4.0));
        s.act(Action::Pause(true));
        s.step(&mut w);
        assert_eq!((s.paused(), s.speed()), (false, 1.0), "neither heard");
        s.act(Action::Skip(true));
        assert_eq!(s.speeding(), 16.0);
        s.step(&mut w);
        assert!(s.skipping());
        s.act(Action::Skip(false));
        s.step(&mut w);
        assert_eq!(s.speed(), 2.0, "back to the speed remembered");
        assert!(!s.skipping());
        s.act(Action::Skip(true));
        s.step(&mut w);
        w.triggers.cutscene = false;
        s.step(&mut w);
        assert_eq!(s.speed(), 2.0, "the scene's end gives it back");
        assert!(!s.skipping());
        s.act(Action::Skip(true));
        s.step(&mut w);
        assert_eq!(s.speed(), 2.0, "nothing to hurry");
        let told = w.take_notices();
        let speeds: Vec<_> = (told.iter())
            .filter_map(|n| match n {
                crate::Notice::Speed(s) => Some(*s),
                _ => None,
            })
            .collect();
        assert_eq!(speeds, [2.0], "a scene's speeds aren't told");
    }

    #[test]
    fn a_trigger_sets_the_speed_within_the_limits() {
        let (mut w, mut s) = (fresh(), Schedule::default());
        let asked = |w: &mut World, s: &mut Schedule, speed| {
            w.triggers.speed = Some(speed);
            s.step(w);
            s.speed()
        };
        assert_eq!(asked(&mut w, &mut s, 2.0), 2.0);
        assert_eq!(asked(&mut w, &mut s, 9.0), 4.0);
        assert_eq!(asked(&mut w, &mut s, 0.1), 0.25);
        // A scene's limit is higher.
        w.triggers.cutscene = true;
        s.step(&mut w);
        assert_eq!(asked(&mut w, &mut s, 9.0), 9.0);
        assert_eq!(asked(&mut w, &mut s, 40.0), 16.0);
    }

    #[test]
    fn orders_refused_when_given_are_never_queued() {
        let (mut w, mut s) = (fresh(), Schedule::default());
        // Not player 2's to order.
        let to = [30.0, 30.0];
        assert!(
            s.give(
                &w,
                2,
                Command::Move {
                    organization: 0,
                    to,
                    facing: None
                }
            )
            .is_err()
        );
        assert!(s.step(&mut w).is_empty());
        assert!(s.record().given.is_empty());
    }

    #[test]
    fn orders_refused_as_they_are_carried_out_are_handed_back_and_recorded() {
        let (mut w, mut s) = (fresh(), Schedule::default());
        // Fine when given, but by its turn the organization has gone.
        let to = [30.0, 30.0];
        s.give(&w, 1, Command::Disband { organization: 0 }).unwrap();
        s.give(
            &w,
            1,
            Command::Move {
                organization: 0,
                to,
                facing: None,
            },
        )
        .unwrap();
        let refused = s.step(&mut w);
        assert_eq!(refused.len(), 1);
        assert_eq!(refused[0].0, 1);
        assert_eq!(s.record().given.len(), 2);
        steps(&mut s, &mut w, 50);
        let mut again = fresh();
        assert_eq!(s.record().replay(&mut again), Ok(()));
        assert_eq!(again.hash(), w.hash());
    }

    #[test]
    fn what_changes_a_match_besides_orders_is_recorded_and_replayed() {
        let fresh = || {
            let mut w = fresh();
            w.rules.raisable.insert("truck".into(), truck());
            w
        };
        let (mut w, mut s) = (fresh(), Schedule::default());
        s.act(Action::Win(3));
        steps(&mut s, &mut w, 20);
        assert_eq!(w.outcome(3), crate::Outcome::Won);
        let organizations = w.organizations.len();
        let raise = |template: &str| Action::Raise {
            template: template.into(),
            owner: 1,
            at: [40.0, 40.0],
            facing: [0.0, 1.0],
        };
        s.act(raise("truck"));
        // As are a template the match can't raise, an owner it hasn't
        // got and a place that isn't on the map.
        s.act(raise("tank"));
        for (owner, at, facing) in [
            (9, [40.0, 40.0], [0.0, 1.0]),
            (1, [f32::NAN, 40.0], [0.0, 1.0]),
            (1, [-1.0, 40.0], [0.0, 1.0]),
            (1, [40.0, 1e9], [0.0, 1.0]),
            (1, [40.0, 40.0], [0.0, 0.0]),
            (1, [40.0, 40.0], [f32::NAN, 1.0]),
        ] {
            s.act(Action::Raise {
                template: "truck".into(),
                owner,
                at,
                facing,
            });
        }
        s.act(Action::Destroy(0));
        // One the match hasn't got is passed over.
        s.act(Action::Destroy(99));
        assert!(s.carry_out(&mut w).is_empty());
        assert_eq!(w.organizations.len(), organizations + 1);
        assert_eq!(w.organizations[organizations].owner, 1);
        assert!(w.destroyed(0));
        steps(&mut s, &mut w, 20);
        s.act(Action::Lose(2));
        steps(&mut s, &mut w, 20);
        assert_eq!(s.record().given.len(), 12);
        let mut again = fresh();
        assert_eq!(s.record().replay(&mut again), Ok(()));
        assert_eq!(again.hash(), w.hash());
    }

    #[test]
    fn a_side_goes_by_the_name_it_is_given() {
        let (mut w, mut s) = (fresh(), Schedule::default());
        let player = w.sides.players[0].id;
        s.act(Action::Name {
            player,
            name: "Bob".into(),
        });
        // One the match hasn't got is passed over.
        s.act(Action::Name {
            player: 99,
            name: "Nobody".into(),
        });
        s.carry_out(&mut w);
        assert_eq!(w.sides.names, [(player, "Bob".to_string())].into());
    }

    #[test]
    fn a_computer_player_goes_by_the_name_it_is_given_not_a_person_s() {
        let (mut w, mut s) = (fresh(), Schedule::default());
        let player = w.sides.players[0].id;
        for player in [player, 99] {
            let name = "Kesselring AI".into();
            s.act(Action::NameComputer { player, name });
        }
        s.carry_out(&mut w);
        let named = [(player, "Kesselring AI".to_string())].into();
        assert_eq!(
            (&w.sides.computers, w.sides.names.is_empty()),
            (&named, true)
        );
    }

    #[test]
    fn pause_and_speed_take_hold_as_they_are_carried_out() {
        let (mut w, mut s) = (fresh(), Schedule::default());
        assert!(!s.paused() && s.speed() == 1.0);
        s.act(Action::Pause(true));
        s.act(Action::Speed(4.0));
        // Asked for, and so what the next to ask finds, but not yet so.
        assert!(s.pausing() && !s.paused());
        assert!(s.speeding() == 4.0 && s.speed() == 1.0);
        let before = w.hash();
        s.carry_out(&mut w);
        assert!(s.paused() && s.pausing() && s.speed() == 4.0);
        // Neither is anything to the match itself.
        assert_eq!(w.hash(), before);
        s.act(Action::Pause(false));
        s.act(Action::Pause(true));
        s.act(Action::Pause(false));
        assert!(!s.pausing() && s.paused());
        s.step(&mut w);
        assert!(!s.paused());
        let given: Vec<u64> = s.record().given.iter().map(|g| g.step).collect();
        assert_eq!(given, [0, 0, 0, 0, 0]);
        // A speed a match isn't played at is passed over.
        for speed in [0.0, -1.0, 0.01, 17.0, f32::NAN, f32::INFINITY] {
            s.act(Action::Speed(speed));
            assert_eq!(s.speeding(), 4.0);
        }
        s.carry_out(&mut w);
        assert_eq!(s.speed(), 4.0);
    }

    #[test]
    fn a_match_already_played_is_not_one_to_replay_into() {
        let (_, s) = played();
        let mut late = fresh();
        late.tick();
        assert_eq!(s.record().replay(&mut late), Err(Diverged { step: 1 }));
    }
}
