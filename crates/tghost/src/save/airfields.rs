//! What a save writes for the planes airfields and carriers have out,
//! their sorties and the stocks they're kept in
//! ([saved-games#save-plane], [saved-games#save-plane-job],
//! [saved-games#save-sortie]).
//!
//! [saved-games#save-plane]: ../../../../docs/spec/saved-games.toml
//! [saved-games#save-plane-job]: ../../../../docs/spec/saved-games.toml
//! [saved-games#save-sortie]: ../../../../docs/spec/saved-games.toml

use std::collections::HashMap;

use tgck::map::{
    ACTIVE, Actor, Aircraft, AircraftMind, Attack, Block, Command, Component, Denizen, DenizenItem,
    Escort, Flight, FlightPath, FlightStates, Fly, Guard, Home, Landing, Mind, MindBase, Recon,
    Sortie, State, TakeOff, Thing,
};
use tgdata::AirJob;
use tgsim::{SavedAir, SavedJob, SavedPhase, SavedSortie, World};

use super::{
    AIRCRAFT_MIND_VERSION, AIRCRAFT_VERSION, COMPONENTS, MIND_BASE_VERSION, PLANE_OUT,
    add_component, idle, remove_components, remove_mind, straight_path,
};

/// The versions the records written here are in.
const DENIZEN_VERSION: u32 = 4;
const SORTIE_VERSION: u32 = 2;
const COMMAND_VERSION: u32 = 3;
/// A command's flags: a target thing, a place, a facing, a speed, and
/// the extra order data every plane's job order has.
const TARGET: u32 = 0x1;
const POSITION: u32 = 0x4;
const FACING: u32 = 0x8;
const SPEED: u32 = 0x10;
const EXTRA: u32 = 0x40;
/// Seconds of flight the path of a plane between legs runs ahead.
const AHEAD: f32 = 1.0;

/// Writes `air` over the things it keeps, and its sorties as `sorties`.
pub(super) fn put_air(
    world: &World,
    air: &SavedAir,
    things: &mut [Thing],
    sorties: &mut Vec<Sortie>,
) {
    let planes: HashMap<u32, &SavedSortie> = (air.sorties.iter())
        .map(|s| (world.units[s.plane].id, s))
        .collect();
    let stocks: HashMap<u32, _> = air.stocks.iter().map(|s| (s.id, s)).collect();
    for thing in things {
        put(world, &planes, &stocks, thing);
        for member in thing.members_mut().into_iter().flatten() {
            put(world, &planes, &stocks, member);
        }
    }
    *sorties = (air.groups.iter().enumerate())
        .map(|(g, group)| Sortie {
            id: group_id(g),
            version: SORTIE_VERSION,
            planes: group.planes.clone(),
            middle: [0.0; 3],
            old: None,
            jobs: match group.job {
                AirJob::Offensive => Sortie::ATTACK,
                AirJob::Defensive => Sortie::DEFEND,
                AirJob::Recon => Sortie::RECON,
                AirJob::Escort => Sortie::ESCORT,
            },
            home: group.home,
            escort: group.escort.map_or(0, group_id),
            target: Some((0, -1)),
        })
        .collect();
}

/// A group's sortie id: any but 0, and no two the same.
fn group_id(g: usize) -> u32 {
    g as u32 + 1
}

fn put(
    world: &World,
    planes: &HashMap<u32, &SavedSortie>,
    stocks: &HashMap<u32, &tgsim::SavedStock>,
    thing: &mut Thing,
) {
    let id = thing.head.id;
    if let Some(saved) = planes.get(&id) {
        put_plane(world, saved, thing);
    }
    if let (Some(stock), Some(actor)) = (stocks.get(&id), thing.actor_mut()) {
        put_stock(stock, actor);
    }
}

/// Writes what `stock` keeps over `actor`'s record of its stock, or as a
/// new one.
fn put_stock(stock: &tgsim::SavedStock, actor: &mut Actor) {
    let inventory = (stock.places.iter())
        .map(|&(out, health)| DenizenItem {
            outside: out.unwrap_or(0),
            health,
        })
        .collect();
    let fresh = Denizen {
        updatable: idle(),
        version: DENIZEN_VERSION,
        sallied: Some(false),
        escort: Some(false),
        inventory: None,
        last_takeoff: Some(0.0),
        waiting: None,
        sorties: None,
    };
    let mut denizen = actor.denizen().cloned().unwrap_or(fresh);
    denizen.version = denizen.version.max(DENIZEN_VERSION);
    denizen.sallied = Some(denizen.sallied.unwrap_or(false));
    denizen.escort = Some(stock.escort);
    denizen.inventory = Some(inventory);
    denizen.last_takeoff = Some(stock.last_takeoff.unwrap_or(0.0));
    denizen.waiting = Some(stock.waiting.clone());
    denizen.sorties = Some(stock.groups.iter().map(|&g| group_id(g)).collect());
    remove_components(actor, &["Denizen"]);
    add_component(actor, Component::Denizen(denizen));
}

/// Writes the plane of `saved` over `thing`: where it is, its flight,
/// and a mind in the state it's in.
fn put_plane(world: &World, saved: &SavedSortie, thing: &mut Thing) {
    let u = saved.plane;
    let [x, y] = world.units[u].position;
    let at = [x, y, saved.altitude];
    thing.head.position = at;
    thing.head.flags |= PLANE_OUT;
    let share = |speed: f32| match saved.top > 0.0 {
        true => speed / saved.top,
        false => 1.0,
    };
    let facing = world.units[u].facing;
    // A plane steering after something rather than flying a laid leg
    // flies on straight ahead, rather than circling as on an empty path.
    let path = match saved.phase {
        SavedPhase::Waiting => FlightPath::empty(),
        _ if saved.path.pieces.is_empty() => {
            let ahead = saved.speed.max(0.0) * AHEAD;
            let to = [x + facing[0] * ahead, y + facing[1] * ahead, saved.altitude];
            straight_path(at, to, saved.speed)
        }
        _ => saved.path.clone(),
    };
    let flight = Flight {
        low: saved.low,
        speed: share(saved.speed),
        height: 1.0,
        unused: [0.0; 3],
        path,
        circling: saved.circling,
        old: None,
        sorties: [0; 3],
        old2: None,
    };
    let aircraft = Aircraft {
        version: AIRCRAFT_VERSION,
        flight: Some(flight),
        updatable: idle(),
    };
    let mind = plane_mind(saved, share(saved.speed));
    let Some(actor) = thing.actor_mut() else {
        return;
    };
    remove_mind(actor);
    remove_components(actor, &["Aircraft"]);
    add_component(actor, Component::Aircraft(aircraft));
    add_component(actor, Component::Mind(Box::new(Mind::Aircraft(mind))));
    // Its mover is what flies it.
    if let State::Decoded { trailer, .. } = &mut actor.state {
        trailer.main_component = COMPONENTS.iter().position(|&c| c == "Mover").unwrap_or(3) as i32;
    }
}

/// The mind of the plane of `saved`, flying at `share` of its top speed:
/// the state it's in, its blocks, and before it's off the runway its job
/// as an order.
fn plane_mind(saved: &SavedSortie, share: f32) -> AircraftMind {
    let home = saved.home;
    let mut blocks = FlightStates::unused();
    let attack = |target: Option<u32>, at: [f32; 2]| Block {
        activity: ACTIVE,
        version: 4,
        state: Attack {
            target: target.unwrap_or(0),
            arrived: Some((false, 0.0)),
            aim: Some((0, target.is_some(), [at[0], at[1], 0.0])),
            old: None,
            part: Some(saved.pass),
            side: Some(saved.turn),
        },
    };
    let state = match saved.phase {
        SavedPhase::Waiting => {
            blocks.waiting = running(());
            "aai_queued"
        }
        SavedPhase::TakingOff => {
            blocks.take_off = running(TakeOff { done: false, home });
            "aai_takeoff"
        }
        SavedPhase::Home => {
            let approach = saved
                .approach
                .map(|(from, to)| ([from[0], from[1], 0.0], [to[0], to[1], 0.0], false));
            blocks.home = Block {
                activity: ACTIVE,
                version: 1,
                state: Home {
                    home,
                    approach: Some(approach.unwrap_or(([0.0; 3], [0.0; 3], false))),
                },
            };
            "aai_join"
        }
        SavedPhase::Landing => {
            blocks.landing = running(Landing { home });
            "aai_landing"
        }
        SavedPhase::Out => match saved.job {
            SavedJob::Attack { target, at } => {
                blocks.attack = attack(target, at);
                "aai_attack"
            }
            SavedJob::Recon(spot) => {
                blocks.recon = running(Recon {
                    arrived: false,
                    spot,
                });
                blocks.fly = Block {
                    activity: ACTIVE,
                    version: 2,
                    state: Fly {
                        start: true,
                        to: [spot[0], spot[1], 0.0],
                        speed: share,
                        ..Fly::default()
                    },
                };
                "aai_recon"
            }
            SavedJob::Escort { enemy, .. } => {
                blocks.escort = running(Escort {
                    sortie: 0,
                    enemy: enemy.unwrap_or(0),
                });
                if enemy.is_some() {
                    blocks.attack = attack(enemy, [0.0; 2]);
                }
                "aai_escort"
            }
            SavedJob::Defend { intruder } => {
                blocks.guard = running(Guard {
                    airfield: home,
                    intruder: intruder.unwrap_or(0),
                });
                if intruder.is_some() {
                    blocks.attack = attack(intruder, [0.0; 2]);
                }
                "aai_guard"
            }
        },
    };
    let commands = match saved.phase {
        SavedPhase::Waiting | SavedPhase::TakingOff => job_order(saved),
        _ => Vec::new(),
    };
    AircraftMind {
        version: AIRCRAFT_MIND_VERSION,
        base: MindBase {
            updatable: idle(),
            version: MIND_BASE_VERSION,
            denizen_jobs: 0,
            target: home,
            commands,
            attack_target: Some(0),
            states: Some(vec![state.into()]),
            command: Some(None),
        },
        states: Some(blocks),
    }
}

/// The order a plane not yet off the runway holds its job as.
fn job_order(saved: &SavedSortie) -> Vec<Command> {
    let order = |name: &str, flags: u32, target: u32, position: [f32; 2]| Command {
        version: COMMAND_VERSION,
        name: name.into(),
        flags: flags | EXTRA,
        target,
        template: String::new(),
        position,
        facing: [0.0; 2],
        speed: 0.0,
        queued: 0,
        option: Some(0),
        formation: Some(String::new()),
        layout: None,
        property: Some(String::new()),
    };
    let command = match saved.job {
        SavedJob::Attack {
            target: Some(target),
            ..
        } => order("kill", TARGET, target, [0.0; 2]),
        SavedJob::Attack { target: None, at } => order("kill", POSITION, 0, at),
        SavedJob::Recon(spot) => order("move", POSITION | FACING | SPEED, 0, spot),
        SavedJob::Escort { lead, .. } => {
            order("guard", TARGET | FACING, lead.unwrap_or(0), [0.0; 2])
        }
        SavedJob::Defend { .. } => order("guard", TARGET | FACING, saved.home, [0.0; 2]),
    };
    vec![command]
}

/// A block in use, at version 0.
fn running<T>(state: T) -> Block<T> {
    Block {
        activity: ACTIVE,
        version: 0,
        state,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn waiting(job: SavedJob) -> SavedSortie {
        SavedSortie {
            plane: 0,
            home: 50,
            group: 0,
            phase: SavedPhase::Waiting,
            job,
            altitude: 1.0,
            speed: 0.0,
            top: 7.0,
            path: FlightPath::empty(),
            circling: false,
            low: false,
            pass: 0,
            turn: 0,
            approach: None,
        }
    }

    #[test]
    fn a_plane_not_yet_off_the_runway_holds_its_job_as_its_order() {
        let order = |job| {
            let mind = plane_mind(&waiting(job), 0.0);
            let c = &mind.base.commands[0];
            (c.name.clone(), c.flags, c.target, c.position)
        };
        let attack = SavedJob::Attack {
            target: Some(7),
            at: [1.0, 2.0],
        };
        assert_eq!(order(attack), ("kill".into(), 0x41, 7, [0.0; 2]));
        let place = SavedJob::Attack {
            target: None,
            at: [1.0, 2.0],
        };
        assert_eq!(order(place), ("kill".into(), 0x44, 0, [1.0, 2.0]));
        assert_eq!(
            order(SavedJob::Recon([3.0, 4.0])),
            ("move".into(), 0x5c, 0, [3.0, 4.0])
        );
        let escort = SavedJob::Escort {
            lead: Some(9),
            enemy: None,
        };
        assert_eq!(order(escort), ("guard".into(), 0x49, 9, [0.0; 2]));
        let defend = SavedJob::Defend { intruder: None };
        assert_eq!(order(defend), ("guard".into(), 0x49, 50, [0.0; 2]));
        let mind = plane_mind(&waiting(SavedJob::Recon([0.0; 2])), 0.0);
        assert_eq!(mind.base.states, Some(vec!["aai_queued".into()]));
        let blocks = mind.states.unwrap();
        assert_eq!(
            (blocks.waiting.activity, blocks.recon.activity),
            (ACTIVE, 0)
        );
    }

    #[test]
    fn a_plane_on_its_job_holds_no_order_and_runs_its_jobs_blocks() {
        let mut saved = waiting(SavedJob::Defend { intruder: Some(4) });
        saved.phase = SavedPhase::Out;
        let mind = plane_mind(&saved, 1.0);
        assert!(mind.base.commands.is_empty());
        assert_eq!(mind.base.states, Some(vec!["aai_guard".into()]));
        let blocks = mind.states.unwrap();
        assert_eq!(
            (blocks.guard.state.airfield, blocks.guard.state.intruder),
            (50, 4)
        );
        assert_eq!(
            (blocks.guard.activity, blocks.attack.activity),
            (ACTIVE, ACTIVE)
        );
        assert_eq!(blocks.attack.state.target, 4);
    }
}
