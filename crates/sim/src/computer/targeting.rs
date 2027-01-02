//! Sharing enemies out among the units of its fighting goals between plans
//! ([computer-players#reaction-targets]).
//!
//! [computer-players#reaction-targets]: ../../../../docs/spec/computer-players.toml

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};

use data::Id;
use data::sai::Reacting;

use super::air::fighting;
use super::fighting::{Told, enemy, engaging};
use super::picture::{combat_value, fixed};
use super::planner::{Approach, Key, Planner, Work};
use crate::{Command, Fighter, Piece, Relation, Target, World};

/// An enemy thing units may be given as a target.
#[derive(Debug, Clone, Copy)]
struct Candidate {
    piece: Piece,
    value: f32,
    /// The combat value of what's engaging it, and of the units it's been
    /// given but for those that had it as their target already.
    given: f32,
}

impl Candidate {
    fn new(world: &World, piece: Piece) -> Candidate {
        Candidate {
            piece,
            value: combat_value(world, piece),
            given: (engaging(world, piece).into_iter())
                .map(|p| combat_value(world, p))
                .sum(),
        }
    }
}

/// Orders setting those of `units` that serve fighting goals on enemy things
/// near them, seen or not, and sending defenders with none to their region.
pub(super) fn pursuits(
    planner: &mut Planner,
    world: &World,
    player: u32,
    units: &[usize],
) -> Vec<Command> {
    let mut by_goal: BTreeMap<Key, Vec<usize>> = BTreeMap::new();
    for &r in units {
        if planner.fighting.retreating(r) {
            continue;
        }
        if let Some(key) = planner.serving_of(r) {
            by_goal.entry(key.clone()).or_default().push(r);
        }
    }
    let ego = planner.held_ego();
    let mut orders = Vec::new();
    for (key, mut units) in by_goal {
        let Some(place) = Place::of(planner, world, &key) else {
            continue;
        };
        units.retain(|r| !place.workers.contains(r));
        let mut share = Share::new(planner, world, player, &ego.reactive_ai, place.region);
        match key {
            Key::Attack(_) | Key::AttackThing(_) => share.attack(&units, place.thing),
            _ => share.defend(&units),
        }
        let Share { chosen, left, .. } = share;
        for (r, piece) in chosen {
            orders.extend(set_on(planner, world, r, piece));
        }
        for r in left {
            planner.fighting.tell(r, Told::Orders);
            let there = world.regions.at(world.centre(r)) == Some(place.region);
            let moving = (world.survivors(r)).any(|u| world.units[u].moving());
            let to = place.approach.order(r, place.to);
            orders.extend((!there && !moving).then_some(to));
        }
        // One whose target is gone has only its goal's orders to go by
        // ([computer-players#recover-orders-counted]).
        //
        // [computer-players#recover-orders-counted]: ../../../../docs/spec/computer-players.toml
        for r in units {
            if (planner.fighting.target(r)).is_some_and(|t| !stands_against(world, player, t)) {
                planner.fighting.tell(r, Told::Orders);
            }
        }
    }
    orders
}

/// Where a goal whose units are given targets is.
struct Place {
    region: usize,
    /// Where in it, and how, planning sends units.
    to: [f32; 2],
    approach: Approach,
    /// What an attack goal is to attack.
    thing: Option<Piece>,
    /// The builders or truck that can carry a goal out, which its other
    /// units escort ([computer-players#escort-targets]).
    ///
    /// [computer-players#escort-targets]: ../../../../docs/spec/computer-players.toml
    workers: Vec<usize>,
}

impl Place {
    /// Goal `key`'s, or `None` for a kind that gives no targets or an attack
    /// on a thing that's dead.
    fn of(planner: &Planner, world: &World, key: &Key) -> Option<Place> {
        let work = planner.carried_work(key);
        let mut place = Place {
            region: 0,
            to: [0.0; 2],
            approach: Approach::Guard,
            thing: None,
            workers: Vec::new(),
        };
        place.region = match (key, work) {
            (&Key::Attack(region) | &Key::Defend(region), _) => region,
            (&Key::AttackThing(piece), _) if !world.left(piece) => {
                place.thing = Some(piece);
                world.regions.at(world.middle(piece))?
            }
            (Key::Construct(_) | Key::Unpack(_), Some(&Work::Sent { region, .. })) => region,
            _ => return None,
        };
        place.to = world.regions.regions[place.region].centre;
        match (key, work) {
            (
                Key::Attack(_),
                Some(&Work::Force {
                    approach: Approach::Onto(piece),
                    ..
                }),
            ) => place.thing = Some(piece),
            (Key::Defend(_), Some(&Work::Force { to, approach, .. })) => {
                (place.to, place.approach) = (to, approach);
            }
            (_, Some(Work::Sent { workers, .. })) => place.workers = workers.clone(),
            _ => {}
        }
        Some(place)
    }
}

/// Whether `piece` is still there and an enemy of `player`'s.
fn stands_against(world: &World, player: u32, piece: Piece) -> bool {
    world.piece_stands(piece)
        && world.sides.relation(player, world.piece_owner(piece)) == Relation::Enemy
}

/// Whether `piece` is one of the enemy things units reacting are given as
/// targets, wherever it is ([computer-players#targets-ignore-fog]).
///
/// [computer-players#targets-ignore-fog]: ../../../../docs/spec/computer-players.toml
fn candidate(world: &World, player: u32, piece: Piece) -> bool {
    let counts = match piece {
        Piece::Organization(e) => enemy(world, player, e),
        Piece::Building(b) => stands_against(world, player, piece) && !world.in_settlement(b),
    };
    counts && targetable(world, piece)
}

/// Whether the enemy's `piece` can be what a region's attack goal is to
/// attack ([computer-players#region-attack-target]).
///
/// [computer-players#region-attack-target]: ../../../../docs/spec/computer-players.toml
pub(super) fn regions_target(world: &World, piece: Piece) -> bool {
    let Piece::Building(b) = piece else {
        return targetable(world, piece);
    };
    let building = &world.buildings[b];
    world.settlement_of(b).is_some() || kind_targeted(world, b, &building.template)
}

/// Whether the building at `b`, standing as one of `template`, can be what a
/// region's attack goal is to attack, whatever has become of it since.
pub(super) fn kind_targeted(world: &World, b: usize, template: &Id) -> bool {
    let fighter = &world.buildings[b].fighter;
    world.rules.gives_component(template, "City")
        || single(world, Piece::Building(b)).is_none()
        || (may_target(fighter) && fighter.destructible)
}

/// The one thing `piece` is, or `None` for a regiment, unpacked or not.
fn single(world: &World, piece: Piece) -> Option<Target> {
    match piece {
        Piece::Organization(r) => {
            (world.lone(r)).then(|| Target::Unit(world.organizations[r].units[0]))
        }
        Piece::Building(b) => {
            let regiment = world.buildings[b].organization.is_some() || world.stood_as(b).is_some();
            (!regiment).then_some(Target::Building(b))
        }
    }
}

/// Whether `piece`'s flags let it be targeted. A regiment, unpacked or not,
/// goes by its own template's, which always do in the games' data, whatever
/// its members' say ([computer-players#candidate-regiment-flags]).
///
/// [computer-players#candidate-regiment-flags]: ../../../../docs/spec/computer-players.toml
fn targetable(world: &World, piece: Piece) -> bool {
    single(world, piece).is_none_or(|thing| world.fighter(thing).is_some_and(may_target))
}

/// Whether a thing's own flags let it be targeted.
fn may_target(fighter: &Fighter) -> bool {
    fighter.targetable && !fighter.flags.iter().any(|f| *f == "invulnerable")
}

/// What `player`'s bombarder looks at in place of `piece` if it's one that
/// houses units: those of its stock that are out
/// ([computer-players#bombarder-stock-targets]), but for planes still flying
/// for the side a captured airfield was taken from, if that's no enemy.
///
/// [computer-players#bombarder-stock-targets]: ../../../../docs/spec/computer-players.toml
fn sent_out(world: &World, player: u32, piece: Piece) -> Option<Vec<Piece>> {
    let home = single(world, piece)?;
    let template = world.template_of(piece.into());
    (world.rules.gives_component(template, "Denizen")).then(|| {
        (world.airbase(home).hangar.iter())
            .filter_map(|berth| world.abroad(berth))
            .filter(|&u| world.units[u].alive())
            .map(|u| Piece::Organization(world.units[u].organization))
            .filter(|&p| stands_against(world, player, p))
            .collect()
    })
}

/// Whether `piece` is a city's centre or another of a city's buildings.
fn city(world: &World, piece: Piece) -> bool {
    matches!(piece, Piece::Building(b) if world.of_city(Target::Building(b)))
}

/// Whether the organization at `r` has a weapon it could use on `piece` from
/// how it stands, but for its range.
fn can_attack(world: &World, r: usize, piece: Piece) -> bool {
    let targets: Vec<Target> = world.targets_of(piece).collect();
    world
        .survivors(r)
        .any(|u| (world.wielded(u)).any(|w| targets.iter().any(|&t| world.bears_on(u, w, t))))
}

/// The order setting the organization at `r` on `piece`, none if that was
/// its target already ([computer-players#same-target]).
///
/// [computer-players#same-target]: ../../../../docs/spec/computer-players.toml
fn set_on(planner: &mut Planner, world: &World, r: usize, piece: Piece) -> Option<Command> {
    if planner.fighting.target(r) == Some(piece) {
        return None;
    }
    let order = match city(world, piece) {
        true => Command::MoveOnto {
            organization: r,
            piece,
        },
        false => Command::Pursue {
            organization: r,
            enemy: piece,
            unit: None,
        },
    };
    planner.fighting.tell(r, Told::Target(Some(piece)));
    Some(order)
}

/// One goal's targets being shared out.
struct Share<'a> {
    planner: &'a Planner,
    world: &'a World,
    player: u32,
    reacting: &'a Reacting,
    /// The place of each region on the goal's island among those nearest
    /// the goal's, and how many steps it is from it.
    near: HashMap<usize, (usize, u32)>,
    /// The units given targets, each with its own.
    chosen: Vec<(usize, Piece)>,
    /// The defenders left over once the targets are shared out.
    left: Vec<usize>,
}

impl<'a> Share<'a> {
    fn new(
        planner: &'a Planner,
        world: &'a World,
        player: u32,
        reacting: &'a Reacting,
        region: usize,
    ) -> Share<'a> {
        Share {
            planner,
            world,
            player,
            reacting,
            near: (world.regions.nearby(region).into_iter().enumerate())
                .map(|(place, (g, steps))| (g, (place, steps)))
                .collect(),
            chosen: Vec::new(),
            left: Vec::new(),
        }
    }

    /// The place of the region `at` is in among those nearest the goal's,
    /// and how many steps it is from it, if a way leads there.
    fn near(&self, at: [f32; 2]) -> Option<(usize, u32)> {
        (self.world.regions.at(at)).and_then(|g| self.near.get(&g).copied())
    }

    /// Shares out an attack goal's targets, the `thing` it's to attack
    /// first ([computer-players#attack-goal-targets]).
    ///
    /// [computer-players#attack-goal-targets]: ../../../../docs/spec/computer-players.toml
    fn attack(&mut self, units: &[usize], thing: Option<Piece>) {
        let world = self.world;
        let thing = thing.filter(|&t| {
            let relation = world.sides.relation(self.player, world.piece_owner(t));
            !world.left(t) && relation == Relation::Enemy && !city(world, t)
        });
        let mut candidates = self.candidates();
        let (bombarders, mut free): (Vec<usize>, Vec<usize>) = (units.iter().copied())
            .filter(|&r| !world.fighting(r))
            .partition(|&r| world.bombards_at_all(r));
        for r in bombarders {
            if self.near(world.centre(r)).is_some()
                && let Some(piece) = self.bombarders_target(r, thing, &candidates)
            {
                self.chosen.push((r, piece));
            }
        }
        free.retain(|&r| {
            (self.near(world.centre(r))).is_some_and(|(_, s)| s < self.reacting.attack_distance)
        });
        if let Some(piece) = thing {
            let mut first = [Candidate::new(world, piece)];
            self.round(&mut free, &mut first, self.reacting.max_attack_advantage);
        }
        self.rounds(&mut free, &mut candidates);
    }

    /// Shares out a region's defend goal's targets, or an escort's
    /// ([computer-players#defend-goal-targets]).
    ///
    /// [computer-players#defend-goal-targets]: ../../../../docs/spec/computer-players.toml
    fn defend(&mut self, units: &[usize]) {
        let world = self.world;
        let mut candidates = self.candidates();
        let ours: f32 = (units.iter())
            .map(|&r| combat_value(world, Piece::Organization(r)))
            .sum();
        let theirs: f32 = candidates.iter().map(|c| c.value).sum();
        if ours < self.reacting.min_attack_advantage * theirs {
            candidates.retain(|c| fighting(world, c.piece));
        }
        let (mut busy, mut free): (Vec<usize>, Vec<usize>) =
            (units.iter()).partition(|&&r| world.fighting(r));
        self.rounds(&mut free, &mut candidates);
        if free.is_empty() {
            let most = self.reacting.min_attack_advantage;
            self.round(&mut busy, &mut candidates, most);
        }
        self.left = free;
    }

    /// The enemy things near enough the goal's region to be taken on, seen
    /// or not ([computer-players#targets-ignore-fog]), in the order they take
    /// their turns ([computer-players#candidate-order]).
    ///
    /// [computer-players#targets-ignore-fog]: ../../../../docs/spec/computer-players.toml
    /// [computer-players#candidate-order]: ../../../../docs/spec/computer-players.toml
    fn candidates(&self) -> Vec<Candidate> {
        let world = self.world;
        let organizations = (0..world.organizations.len()).map(Piece::Organization);
        let buildings = (0..world.buildings.len()).map(Piece::Building);
        let mut out: Vec<_> = (organizations.chain(buildings))
            .filter(|&p| candidate(world, self.player, p))
            .filter_map(|p| {
                let (region, steps) = self.near(world.middle(p))?;
                if steps > self.reacting.attack_distance {
                    return None;
                }
                let owner = world.piece_owner(p);
                let side = world.sides.players.iter().position(|s| s.id == owner);
                // Things are listed in the order they were made.
                let (still, since, made) = match p {
                    Piece::Organization(e) => (fixed(world, e), world.organizations[e].crossed, e),
                    Piece::Building(b) => (true, world.buildings[b].created, b),
                };
                Some(((region, still, side), since, Reverse(made), p))
            })
            .collect();
        out.sort_by(|a, b| {
            (a.0.cmp(&b.0))
                .then(b.1.total_cmp(&a.1))
                .then(a.2.cmp(&b.2))
        });
        (out.into_iter())
            .map(|(.., p)| Candidate::new(world, p))
            .collect()
    }

    /// What a bombarder on an attack goal is set on, if there's anything
    /// near the goal ([computer-players#bombarder-targets]).
    ///
    /// [computer-players#bombarder-targets]: ../../../../docs/spec/computer-players.toml
    fn bombarders_target(
        &self,
        r: usize,
        thing: Option<Piece>,
        candidates: &[Candidate],
    ) -> Option<Piece> {
        let world = self.world;
        let from = world.centre(r);
        let nearest = |pieces: Vec<Piece>| {
            (pieces.into_iter())
                .map(|p| (p, crate::distance(world.middle(p), from)))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(piece, _)| piece)
        };
        let any = nearest(candidates.iter().map(|c| c.piece).collect())?;
        let strong = (candidates.iter())
            .flat_map(|c| {
                sent_out(world, self.player, c.piece)
                    .unwrap_or_else(|| Vec::from_iter((c.value > 0.0).then_some(c.piece)))
            })
            .collect();
        nearest(strong).or(thing).or(Some(any))
    }

    /// Goes round `candidates` twice, up to each advantage.
    fn rounds(&mut self, free: &mut Vec<usize>, candidates: &mut [Candidate]) {
        for most in [
            self.reacting.min_attack_advantage,
            self.reacting.max_attack_advantage,
        ] {
            self.round(free, candidates, most);
        }
    }

    /// Has each of `candidates` in turn take the nearest of `free` that can
    /// attack it until it's been given more than `most` times its value.
    /// Those the last to want any passed over drop out of `free`.
    fn round(&mut self, free: &mut Vec<usize>, candidates: &mut [Candidate], most: f32) {
        let world = self.world;
        let mut passed: Vec<usize> = Vec::new();
        for c in candidates {
            if c.given > most * c.value {
                continue;
            }
            // Those the one before passed over are offered again.
            free.append(&mut passed);
            if free.is_empty() {
                return;
            }
            let at = world.middle(c.piece);
            let distance = |r: usize| crate::distance(world.centre(r), at);
            free.sort_by(|&a, &b| distance(a).total_cmp(&distance(b)).then(a.cmp(&b)));
            let mut offered = std::mem::take(free).into_iter();
            while c.given <= most * c.value {
                let Some(r) = offered.next() else {
                    // It went through them all: the round ends.
                    return;
                };
                if !can_attack(world, r, c.piece) {
                    passed.push(r);
                    continue;
                }
                self.chosen.push((r, c.piece));
                if self.planner.fighting.target(r) != Some(c.piece) {
                    c.given += combat_value(world, Piece::Organization(r));
                }
            }
            free.extend(offered);
        }
    }
}
