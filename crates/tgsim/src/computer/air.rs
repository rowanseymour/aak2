//! Air attack goals: one on each enemy thing it knows of, carried out by
//! a plane; and what's known of its airfields' and carriers' planes.

use std::collections::HashMap;

use tgdata::AirJob;
use tgdata::sai::Ego;

use super::fighting::piece_worth;
use super::flares::attack_on;
use super::liking::Parts;
use super::picture::Picture;
use super::planner::{Goal, Key, Planner, Work};
use crate::{Piece, Target, World};

/// The game time until which each thing it sent an air attack at isn't
/// attacked from the air again.
#[derive(Debug, Default)]
pub(super) struct Memory {
    struck: HashMap<Piece, f32>,
}

impl Memory {
    /// Notes that air attacks went out at `struck` at game time `now`, in mood
    /// `ego`.
    pub fn sent(&mut self, ego: &Ego, now: f32, struck: impl IntoIterator<Item = Piece>) {
        let air = &ego.goal_engine.combat.air_attacks;
        let until = now + air.min_time_between_attacks.max(0.0);
        self.struck.extend(struck.into_iter().map(|p| (p, until)));
    }
}

pub(super) fn goals(planner: &mut Planner, picture: &Picture) -> Vec<Goal> {
    if !planner.sends_air_attacks() || planes(picture, &[AirJob::Offensive]).is_empty() {
        return Vec::new();
    }
    let world = picture.world;
    (planner.air.struck).retain(|_, &mut until| world.time < until);
    let ego = planner.ego();
    let air = &ego.goal_engine.combat.air_attacks;
    let mut out = Vec::new();
    for known in &picture.known {
        let Some(region) = picture.region(known.at) else {
            continue;
        };
        if planner.air.struck.contains_key(&known.piece) {
            continue;
        }
        // What it can't see, it weighs as it last saw it: in no fight, whole.
        let fighting = known.seen && fighting(world, known.piece);
        let health = match known.seen {
            true => health(picture, known.piece),
            false => 1.0,
        };
        let mut priority = piece_worth(ego, picture, known.piece, Parts::TARGET);
        let mut bonus = false;
        if fighting {
            priority *= air.engaged_bonus;
            bonus = true;
        }
        if (air.target_damage_floor..air.target_damage_ceiling).contains(&health) {
            priority *= air.target_damage_bonus;
            bonus = true;
        }
        if health < air.absolute_min_health {
            priority *= match fighting {
                true => air.absolute_min_health_engaged_mult,
                false => air.absolute_min_health_unengaged_mult,
            };
            bonus = true;
        }
        if known.seen && resupplying(picture, known.piece) {
            priority *= air.resupplying_mult;
            bonus = true;
        }
        let supporting = planner.carried_out(&Key::Attack(region));
        if supporting {
            priority *= air.support_ground_attack_bonus;
        } else if !bonus {
            priority *= air.no_bonus_penalty;
        }
        if priority <= 0.0 {
            continue;
        }
        priority += attack_on(planner.flares.heeded(), known.piece);
        out.push(Goal {
            key: Key::AirAttack(known.piece),
            priority,
            cost: 0.0,
            work: Work::AirAttack {
                target: known.piece,
                at: known.at,
                seen: known.seen,
            },
        });
    }
    out
}

/// Whether a thing is in a fight: an organization engaging or engaged, a
/// building shooting at something or under attack.
pub(super) fn fighting(world: &World, piece: Piece) -> bool {
    match piece {
        Piece::Organization(r) => world.fighting(r),
        Piece::Building(b) => {
            let shooting = match world.buildings[b].target {
                Some(Target::Unit(u)) => world.units[u].alive(),
                Some(Target::Building(t)) => world.buildings[t].standing(),
                None => false,
            };
            shooting
                || (0..world.organizations.len())
                    .any(|e| world.organizations[e].engaged.contains(&piece) && !world.destroyed(e))
        }
    }
}

/// A thing's share of its health left.
fn health(picture: &Picture, piece: Piece) -> f32 {
    let world = picture.world;
    match piece {
        Piece::Organization(r) => picture.health(r),
        Piece::Building(b) => world.health_share(Target::Building(b)).unwrap_or(1.0),
    }
}

/// Whether a thing is being made good: an organization hurt and in
/// supply.
fn resupplying(picture: &Picture, piece: Piece) -> bool {
    match piece {
        Piece::Organization(r) => {
            picture.world.organizations[r].in_supply && picture.health(r) < 1.0
        }
        Piece::Building(_) => false,
    }
}

/// The planes groups for any of `jobs` fly, in the stocks of its side's
/// airfields and carriers, each by its base and its place there
/// ([computer-players#one-goal-per-unit]).
///
/// [computer-players#one-goal-per-unit]: ../../../../docs/spec/computer-players.toml
pub(super) fn planes(picture: &Picture, jobs: &[AirJob]) -> Vec<(Target, usize)> {
    let world = picture.world;
    let carriers = (picture.organizations.iter()).flat_map(|&r| world.survivors(r));
    let bases =
        (picture.buildings.iter().map(|&b| Target::Building(b))).chain(carriers.map(Target::Unit));
    let mut out = Vec::new();
    for base in bases {
        let hangar = &world.airbase(base).hangar;
        out.extend(
            (hangar.iter().enumerate())
                .filter(|(_, berth)| berth.health > 0.0 || berth.out.is_some())
                .map(|(i, _)| (base, i))
                .filter(|&(base, i)| jobs.iter().any(|&job| flies(world, base, i, job))),
        );
    }
    out
}

/// Whether its base's group for `job` flies a plane.
pub(super) fn flies(world: &World, base: Target, berth: usize, job: AirJob) -> bool {
    let group = world.airfield(base).and_then(|a| a.group(job));
    let berth = world.airbase(base).hangar.get(berth);
    (group.zip(berth)).is_some_and(|(g, b)| g.templates.contains(&b.template))
}

/// The unit a plane is while it's out, its place in its base's stock
/// taken up by a sortie.
fn flying(world: &World, base: Target, berth: usize) -> Option<usize> {
    let s = world.airbase(base).hangar.get(berth)?.out?;
    world.sorties.get(s)?.plane
}

/// Whether a plane is out, away from its base's stock.
pub(super) fn plane_out(world: &World, base: Target, berth: usize) -> bool {
    (world.airbase(base).hangar.get(berth)).is_some_and(|b| b.out.is_some())
}

/// Where a plane is: its own place while it flies, else its base's.
pub(super) fn plane_at(world: &World, base: Target, berth: usize) -> [f32; 2] {
    match flying(world, base, berth) {
        Some(u) => world.units[u].position,
        None => base_at(world, base),
    }
}

/// Where a plane's base is.
pub(super) fn base_at(world: &World, base: Target) -> [f32; 2] {
    match base {
        Target::Unit(u) => world.units[u].position,
        Target::Building(b) => world.buildings[b].position,
    }
}

/// The speed of a plane's kind.
pub(super) fn kind_speed(world: &World, base: Target, berth: usize) -> f32 {
    let template = &world.airbase(base).hangar[berth].template;
    let speeds = (world.rules.raisable.get(template).into_iter())
        .flat_map(|o| o.members.iter().map(|m| m.speed));
    let speed = speeds.fold(f32::INFINITY, f32::min);
    if speed.is_finite() { speed } else { 0.0 }
}

/// A plane's speed, sight radius and combat value: its own while it
/// flies, else its kind's.
pub(super) fn plane_scout(world: &World, base: Target, berth: usize) -> [f32; 3] {
    let template = &world.airbase(base).hangar[berth].template;
    let sight = world.rules.sights.get(template).map_or(0.0, |s| s.range);
    match flying(world, base, berth) {
        Some(u) => [world.units[u].speed_max, sight, world.unit_value(u)],
        None => {
            let speed = kind_speed(world, base, berth);
            [speed, sight, world.template_value(template)]
        }
    }
}
