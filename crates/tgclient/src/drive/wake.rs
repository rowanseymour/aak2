//! Playing the match on until something needs the person playing, as they
//! watch it play, looking each slice of game time at what the screen shows
//! and nothing the fog hides: by default what they'd turn to, or only what
//! they said they're waiting for.

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use serde::Serialize;

use super::look::{self, Said, Thing};
use super::turn;
use super::{Refused, play};
use crate::{Orders, Sim};

/// Game seconds played between looks, which is how soon after something
/// happens play stops for it.
pub(super) const SLICE: f32 = 0.5;
/// The most game seconds one play on takes.
pub(super) const MOST: f32 = 600.0;

/// What's waited for, as a line of words: `objective NAME
/// active|completed|failed`, `gone THING`, `exists THING`, `idle THING`,
/// `time SECONDS`, `money AMOUNT` or `end`, where a thing is an id, or one
/// of the player's by its template.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Awaited {
    Objective { name: String, standing: String },
    Gone(turn::Thing),
    Exists(turn::Thing),
    Idle(turn::Thing),
    Time(f32),
    Money(f32),
    End,
}

impl Awaited {
    pub(super) fn parse(line: &str) -> Result<Awaited, Refused> {
        let words: Vec<&str> = line.split_whitespace().collect();
        let number = |word: &str| {
            word.parse::<f32>()
                .ok()
                .filter(|n| n.is_finite())
                .ok_or_else(|| bad(line))
        };
        Ok(match words[..] {
            [
                "objective",
                name,
                standing @ ("active" | "completed" | "failed"),
            ] => Awaited::Objective {
                name: name.into(),
                standing: standing.into(),
            },
            ["gone", thing] => Awaited::Gone(turn::Thing::read(thing)),
            ["exists", thing] => Awaited::Exists(turn::Thing::read(thing)),
            ["idle", thing] => Awaited::Idle(turn::Thing::read(thing)),
            ["time", at] => Awaited::Time(number(at)?),
            ["money", amount] => Awaited::Money(number(amount)?),
            ["end"] => Awaited::End,
            _ => return Err(bad(line)),
        })
    }

    fn met(&self, world: &mut World, things: &[Thing]) -> Result<bool, Refused> {
        fn found<'a>(
            things: &'a [Thing],
            named: &'a turn::Thing,
        ) -> impl Iterator<Item = &'a Thing> {
            things.iter().filter(move |t| named.names(t))
        }
        Ok(match self {
            Awaited::Objective { name, standing } => {
                let player = (world.resource::<crate::Local>().0).ok_or("nobody to play")?;
                let held = look::objectives(&world.resource::<Sim>().0, player);
                (held.iter()).any(|(_, o)| o.name == *name && o.standing == standing)
            }
            Awaited::Gone(named) => found(things, named).next().is_none(),
            Awaited::Exists(named) => found(things, named).next().is_some(),
            Awaited::Idle(named) => {
                let mut them = found(things, named).peekable();
                them.peek().is_some() && them.all(|t| !t.moving)
            }
            Awaited::Time(at) => world.resource::<Sim>().0.time >= *at,
            Awaited::Money(amount) => {
                let player = (world.resource::<crate::Local>().0).ok_or("nobody to play")?;
                play::Resources::of(world, player).economy.money >= *amount
            }
            // Play stops once the match is over in any case.
            Awaited::End => false,
        })
    }
}

fn bad(line: &str) -> Refused {
    Refused::BadRequest {
        why: format!(
            "can't wait until {line:?}: it's objective NAME active|completed|failed, \
             gone THING, exists THING, idle THING, time SECONDS, money AMOUNT or end"
        ),
    }
}

/// Why play stopped, and what it's about, by id.
#[derive(Debug, Clone, PartialEq, Serialize, schemars::JsonSchema)]
#[serde(tag = "why", rename_all = "snake_case")]
pub(crate) enum Stopped {
    /// The match is over.
    Over,
    /// What was waited for came about.
    Until,
    /// Something of the player's is gone.
    Lost { thing: u32 },
    /// Something of the player's began losing health.
    Attacked { thing: u32 },
    /// The screen said something: a message, a subtitle or an objective.
    Said,
    /// Something new of the player's came: recruited, built or handed over.
    Out { thing: u32 },
    /// An enemy's thing came into sight for the first time.
    Sighted { thing: u32 },
    /// Something of the player's that was moving as play began stopped.
    Idle { thing: u32 },
    /// The time given ran out.
    Time,
}

/// How far playing on got, and why it stopped there.
#[derive(Debug, Clone, PartialEq, Serialize, schemars::JsonSchema)]
pub(crate) struct PlayedOn {
    /// The game time it began at.
    pub(crate) from: f32,
    /// The game time it stopped at.
    pub(crate) to: f32,
    pub(crate) stopped: Vec<Stopped>,
}

/// What the player's thing was at the last look.
#[derive(Debug, Clone, Copy)]
struct Mine {
    health: f32,
}

/// A match being played on until something needs the player.
pub(super) struct PlayingOn {
    from: f32,
    until: f32,
    awaited: Option<Awaited>,
    /// How many lines had been heard when it began.
    told: u64,
    /// Everything the player knew of when it began, by id.
    known: HashSet<u32>,
    /// The player's things at the last look, by id.
    mine: HashMap<u32, Mine>,
    /// The player's things moving as it began, by id, the only ones that
    /// stop play as they go idle: one standing still can shuffle in place,
    /// or take in new members walking to their places, with nothing to
    /// turn to.
    busy: HashSet<u32>,
    /// The player's things losing health at the last look, by id, which
    /// stop play only as they begin to.
    pub(super) losing: HashSet<u32>,
}

impl PlayingOn {
    /// Begins playing on for at most `seconds`, for what's `awaited` or
    /// else what the player would turn to, with what was losing health when
    /// play last stopped.
    pub(super) fn begin(
        world: &mut World,
        seconds: f32,
        awaited: Option<Awaited>,
        losing: HashSet<u32>,
    ) -> Result<PlayingOn, Refused> {
        if !(0.0..=MOST).contains(&seconds) {
            return Err(format!("takes 0 to {MOST} seconds").into());
        }
        world.get_resource::<Orders>().ok_or("no match")?;
        let from = world.resource::<Sim>().0.time;
        let things = look::things(world, false);
        Ok(PlayingOn {
            from,
            until: from + seconds,
            awaited,
            told: world.resource::<Said>().told,
            known: things.iter().map(|t| t.id).collect(),
            mine: mine(&things),
            busy: (things.iter())
                .filter(|t| t.section == "mine" && t.moving)
                .map(|t| t.id)
                .collect(),
            losing,
        })
    }

    /// Looks at the match, saying why play stops, if it does.
    pub(super) fn look(&mut self, world: &mut World) -> Result<Option<PlayedOn>, Refused> {
        let things = look::things(world, false);
        let now = world.resource::<Sim>().0.time;
        let mut stopped = Vec::new();
        if play::Outcome::of(&world.resource::<Sim>().0).over {
            stopped.push(Stopped::Over);
        }
        match &self.awaited {
            Some(awaited) => {
                if awaited.met(world, &things)? {
                    stopped.push(Stopped::Until);
                }
            }
            None => stopped.extend(self.turned_to(world, &things)),
        }
        // Until the next, what's changed is what it's changed from.
        let losing = (things.iter())
            .filter(|t| t.section == "mine")
            .filter(|t| self.mine.get(&t.id).is_some_and(|m| t.health < m.health))
            .map(|t| t.id);
        self.losing = losing.collect();
        self.mine = mine(&things);
        // Less than half a step left plays no more.
        let step = world.resource::<Sim>().0.step();
        if stopped.is_empty() && now >= self.until - step / 2.0 {
            stopped.push(Stopped::Time);
        }
        Ok((!stopped.is_empty()).then_some(PlayedOn {
            from: self.from,
            to: now,
            stopped,
        }))
    }

    /// What the player would turn to since the last look.
    fn turned_to(&self, world: &World, things: &[Thing]) -> Vec<Stopped> {
        let mut stopped = Vec::new();
        let now: HashSet<u32> = things.iter().map(|t| t.id).collect();
        let mut lost: Vec<u32> = (self.mine.keys())
            .filter(|id| !now.contains(id))
            .copied()
            .collect();
        lost.sort_unstable();
        stopped.extend(lost.into_iter().map(|thing| Stopped::Lost { thing }));
        let mine = things.iter().filter(|t| t.section == "mine");
        for t in mine.clone() {
            let Some(was) = self.mine.get(&t.id) else {
                continue;
            };
            if t.health < was.health && !self.losing.contains(&t.id) {
                stopped.push(Stopped::Attacked { thing: t.id });
            }
        }
        if world.resource::<Said>().told > self.told {
            stopped.push(Stopped::Said);
        }
        // What's handed over was known already, but wasn't the player's.
        let out = mine.clone().filter(|t| !self.mine.contains_key(&t.id));
        stopped.extend(out.map(|t| Stopped::Out { thing: t.id }));
        let enemy = (things.iter()).filter(|t| t.section == "seen" && t.relation == Some("enemy"));
        let sighted = enemy.filter(|t| !self.known.contains(&t.id));
        stopped.extend(sighted.map(|t| Stopped::Sighted { thing: t.id }));
        for t in mine {
            if !t.moving && self.busy.contains(&t.id) {
                stopped.push(Stopped::Idle { thing: t.id });
            }
        }
        stopped
    }

    /// Game seconds left to play.
    pub(super) fn left(&self, world: &World) -> f32 {
        self.until - world.resource::<Sim>().0.time
    }
}

fn mine(things: &[Thing]) -> HashMap<u32, Mine> {
    (things.iter())
        .filter(|t| t.section == "mine")
        .map(|t| (t.id, Mine { health: t.health }))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_waited_for_is_read_from_words() {
        assert_eq!(
            Awaited::parse("objective objective_2 completed"),
            Ok(Awaited::Objective {
                name: "objective_2".into(),
                standing: "completed".into()
            })
        );
        assert_eq!(
            Awaited::parse("exists usa_truck_supply"),
            Ok(Awaited::Exists(turn::Thing::Template(
                "usa_truck_supply".into()
            )))
        );
        assert_eq!(
            Awaited::parse("idle 4097"),
            Ok(Awaited::Idle(turn::Thing::Id(4097)))
        );
        assert_eq!(Awaited::parse("money 300"), Ok(Awaited::Money(300.0)));
        for wrong in ["", "objective x won", "time soon", "gone", "end now"] {
            assert!(
                matches!(Awaited::parse(wrong), Err(Refused::BadRequest { .. })),
                "{wrong}"
            );
        }
    }

    #[test]
    fn a_template_names_only_the_players_own() {
        let thing = |section| Thing {
            section,
            kind: "organization",
            template: "usa_truck_supply".into(),
            id: 7,
            kingdom: 1,
            at: [0.0, 0.0],
            units: Some(1),
            health: 1.0,
            moving: false,
            last_seen: None,
            relation: None,
            formation: None,
            orders: None,
        };
        let named = turn::Thing::read("usa-truck-supply");
        assert!(named.names(&thing("mine")));
        assert!(!named.names(&thing("seen")));
        assert!(turn::Thing::read("7").names(&thing("seen")));
    }

    fn playing() -> World {
        let mut world = World::new();
        world.insert_resource(Sim(crate::orders::testing::fresh()));
        world.insert_resource(crate::Local(Some(1)));
        world.insert_resource(crate::Selection::default());
        world.init_resource::<Said>();
        let (_host, orders, _) = crate::orders::testing::joined(&[1]);
        world.insert_resource(orders);
        world
    }

    #[test]
    fn play_stops_once_the_time_runs_out() {
        let mut world = playing();
        let mut on = PlayingOn::begin(&mut world, 1.0, None, HashSet::new()).unwrap();
        assert_eq!(on.look(&mut world), Ok(None));
        world.resource_mut::<Sim>().0.time = 1.0;
        let played = on.look(&mut world).unwrap().unwrap();
        assert_eq!(played.stopped, [Stopped::Time]);
    }

    #[test]
    fn play_stops_when_the_screen_says_something_or_a_thing_is_hurt() {
        let mut world = playing();
        let mut on = PlayingOn::begin(&mut world, 10.0, None, HashSet::new()).unwrap();
        world.resource_mut::<Said>().told += 1;
        let played = on.look(&mut world).unwrap().unwrap();
        assert_eq!(played.stopped, [Stopped::Said]);
        let on = PlayingOn::begin(&mut world, 10.0, None, HashSet::new()).unwrap();
        let mut things = look::things(&world, false);
        things[0].health = 0.5;
        let attacked = on.turned_to(&world, &things);
        assert_eq!(attacked, [Stopped::Attacked { thing: 1 }]);
        let losing = PlayingOn {
            losing: HashSet::from([1]),
            ..on
        };
        assert_eq!(
            losing.turned_to(&world, &things),
            [],
            "it was losing already"
        );
        let mut handed = things.clone();
        handed[1].section = "mine";
        assert!(
            losing
                .turned_to(&world, &handed)
                .contains(&Stopped::Out { thing: 3 })
        );
        things.remove(0);
        assert_eq!(
            losing.turned_to(&world, &things)[0],
            Stopped::Lost { thing: 1 }
        );
    }

    #[test]
    fn waiting_for_something_stops_only_for_it() {
        let mut world = playing();
        let gone = Awaited::parse("gone 3").unwrap();
        let mut on = PlayingOn::begin(&mut world, 10.0, Some(gone), HashSet::new()).unwrap();
        world.resource_mut::<Said>().told += 1;
        assert_eq!(on.look(&mut world), Ok(None));
        let exists = Awaited::parse("exists 3").unwrap();
        let mut on = PlayingOn::begin(&mut world, 10.0, Some(exists), HashSet::new()).unwrap();
        let played = on.look(&mut world).unwrap().unwrap();
        assert_eq!(played.stopped, [Stopped::Until]);
    }

    #[test]
    fn play_stops_for_idle_only_for_what_was_busy_as_it_began() {
        let mut world = playing();
        let walk = |world: &mut World, to| {
            let sim = &mut world.resource_mut::<Sim>().0;
            let walk = tgsim::Command::Move {
                organization: 0,
                to,
                facing: None,
            };
            sim.apply(1, walk).unwrap();
            // As a turn's orders do, it plays on until it's set off.
            while !look::things(world, false)[0].moving {
                world.resource_mut::<Sim>().0.tick();
            }
        };
        let played = |world: &mut World, on: &mut PlayingOn| loop {
            if let Some(played) = on.look(world).unwrap() {
                break played;
            }
            world.resource_mut::<Sim>().0.tick();
        };
        // Idle as it began, then moved a little and stood again, as one
        // jostled in place does.
        let mut on = PlayingOn::begin(&mut world, 5.0, None, HashSet::new()).unwrap();
        walk(&mut world, [10.0, 11.0]);
        assert_eq!(played(&mut world, &mut on).stopped, [Stopped::Time]);
        // Sent somewhere as it began.
        walk(&mut world, [10.0, 14.0]);
        let mut on = PlayingOn::begin(&mut world, 30.0, None, HashSet::new()).unwrap();
        let stopped = played(&mut world, &mut on).stopped;
        assert_eq!(stopped, [Stopped::Idle { thing: 1 }]);
    }
}
