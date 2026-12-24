//! How much a computer player's mood likes things: their worth, its
//! `[ActorPriority]` for them and goals' preferences for units.

use tgdata::Id;
use tgdata::sai::{ActorPriority, Ego, GoalPriority};

use super::picture::Picture;
use crate::{Piece, World};

/// Whether something of `template` has the property `property`.
pub(super) fn has(world: &World, template: &Id, property: &Id) -> bool {
    (world.rules.kinds.get(template)).is_some_and(|k| {
        k.properties
            .iter()
            .any(|p| p.as_str().eq_ignore_ascii_case(property.as_str()))
    })
}

/// Whether any of `templates` is `actor` or has `property`, as an entry
/// naming one or the other asks.
fn matches(world: &World, templates: &[&Id], actor: Option<&Id>, property: Option<&Id>) -> bool {
    templates.iter().any(|t| {
        actor.is_some_and(|a| a.as_str().eq_ignore_ascii_case(t.as_str()))
            || property.is_some_and(|p| has(world, t, p))
    })
}

/// How many things of its own have `property` or are of one of
/// `templates`.
pub(super) fn owned(picture: &Picture, templates: &[&Id], property: Option<&Id>) -> usize {
    let world = picture.world;
    let organizations = (picture.organizations.iter()).map(|&r| Piece::Organization(r));
    let buildings = picture.buildings.iter().map(|&b| Piece::Building(b));
    let own = organizations.chain(buildings);
    own.filter(|&p| {
        let theirs = picture.templates(p);
        match property {
            Some(property) => theirs.iter().any(|t| has(world, t, property)),
            None => theirs.first().is_some_and(|t| templates.first() == Some(t)),
        }
    })
    .count()
}

/// What the mood's `[ActorPriority]` makes of a thing made of `templates`,
/// its own first: the best of the entries that apply, each its value less
/// its repeat penalty for each the side has, plus its one-time bonus if it
/// has none. For a thing that's `existing`, one fewer is counted and
/// there's no one-time bonus.
pub(super) fn priority(ego: &Ego, picture: &Picture, templates: &[&Id], existing: bool) -> f32 {
    let world = picture.world;
    let entries = &ego.goal_engine.actor_priority;
    (entries.iter())
        .filter(|e| applies(world, templates, e))
        .map(|e| entry_priority(e, picture, templates, existing))
        .max_by(f32::total_cmp)
        .unwrap_or(0.0)
}

/// Whether the priority entry `e` is for a thing made of `templates`.
fn applies(world: &World, templates: &[&Id], e: &ActorPriority) -> bool {
    matches(
        world,
        templates,
        e.actor_ids.as_ref(),
        e.property_ids.as_ref(),
    )
}

fn entry_priority(e: &ActorPriority, picture: &Picture, templates: &[&Id], existing: bool) -> f32 {
    let property = e
        .property_ids
        .as_ref()
        .filter(|_| e.count_all_property_actors);
    let mut n = owned(picture, templates, property);
    if existing {
        n = n.saturating_sub(1);
    }
    let once = match n == 0 && !existing {
        true => e.one_time_bonus,
        false => 0.0,
    };
    e.value - e.repeat_penalty * n as f32 + once
}

/// The most of a kind of thing, by `templates`, it recruits in one think.
pub(super) fn most_per_think(ego: &Ego, world: &World, templates: &[&Id]) -> u32 {
    let engine = &ego.goal_engine;
    let set = (engine.actor_priority.iter())
        .filter(|e| applies(world, templates, e))
        .map(|e| e.max_recruited_per_think)
        .find(|&m| m > 0);
    set.unwrap_or(engine.default_max_recruited_per_think)
}

/// Which parts of a thing's worth a use weighs besides what it brings
/// (`computer-players#worth-uses`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Parts {
    /// Its own side's and its enemies' strength where it is.
    pub enemy: bool,
    /// The computer player's things it supplies.
    pub supplies: bool,
    /// Its strength.
    pub military: bool,
    /// How far it is from the computer player's centre.
    pub distance: bool,
}

impl Parts {
    /// What it brings alone: its economic worth.
    pub const ECONOMIC: Parts = Parts {
        enemy: false,
        supplies: false,
        military: false,
        distance: false,
    };
    /// A target to attack.
    pub const TARGET: Parts = Parts {
        distance: true,
        ..Parts::OPERATION
    };
    /// A thing to aim a special operation at.
    pub const OPERATION: Parts = Parts {
        enemy: false,
        supplies: true,
        military: true,
        distance: false,
    };
    /// A thing to defend, or one a request is for.
    pub const MILITARY: Parts = Parts {
        enemy: false,
        supplies: false,
        military: true,
        distance: false,
    };
    /// A thing of its own kept: repaired or built.
    pub const KEPT: Parts = Parts {
        enemy: true,
        supplies: true,
        military: true,
        distance: false,
    };
    /// A thing of its own got rid of: sold or disbanded.
    pub const ALL: Parts = Parts {
        distance: true,
        ..Parts::KEPT
    };
}

/// One thing weighed: a building, a unit, or what an organization's own
/// template brings.
#[derive(Clone, Debug)]
pub(super) struct One<'a> {
    pub template: &'a Id,
    /// What it unpacks into, for a packed building.
    pub unpacks: Option<&'a Id>,
    /// Where it's weighed, if anywhere.
    pub at: Option<[f32; 2]>,
    /// Whether its template can move.
    pub mobile: bool,
    /// Its strength as it stands, which a thing that can't move is worth.
    pub strength: f32,
    /// Whether it stands yet, rather than being weighed for building.
    pub standing: bool,
    /// What's left out of what it supplies: itself, and its regiment or
    /// settlement.
    pub own: Vec<Piece>,
}

/// What `things`, together one thing of `side`'s, are worth to the
/// computer player with `parts` weighed, reckoned by `side`'s income.
pub(super) fn worth(ego: &Ego, picture: &Picture, side: u32, parts: Parts, things: &[One]) -> f32 {
    let balance = picture.balance_of(side);
    let mut out = 0.0;
    for one in things {
        let mut brings = brings(ego, picture.world, &balance, one);
        if parts.enemy
            && let Some(at) = one.at
        {
            let factor = enemy_factor(ego, picture, at);
            brings = match brings < 0.0 {
                true => brings / factor,
                false => brings * factor,
            };
        }
        let supplies = match parts.supplies {
            true => supplied(ego, picture, side, one),
            false => 0.0,
        };
        let military = match parts.military {
            true => military(ego, picture.world, one),
            false => 0.0,
        };
        let distance = match (parts.distance, one.at) {
            (true, Some(at)) => distance_factor(ego, picture.world, picture.side_centre, at),
            _ => 1.0,
        };
        out += (brings + supplies + military) * distance * ego.goal_engine.actor_value.scaling_mult;
    }
    out
}

/// What a thing's worth is scaled by at `at`, by how far that is from
/// its side's `centre` over the map's diagonal
/// ([computer-players#worth-distance]).
///
/// [computer-players#worth-distance]: ../../../../docs/spec/computer-players.toml
pub(super) fn distance_factor(
    ego: &Ego,
    world: &World,
    centre: Option<[f32; 2]>,
    at: [f32; 2],
) -> f32 {
    let size = world.pathing.size();
    let on_map = |p: [f32; 2]| p.iter().all(|c| (0.0..=size).contains(c));
    let Some(centre) = centre.filter(|&c| on_map(c) && on_map(at)) else {
        return 1.0;
    };
    let v = &ego.goal_engine.actor_value;
    let diagonal = size * std::f32::consts::SQRT_2;
    let near = 1.0 - crate::distance(at, centre) / diagonal;
    v.distance_mult_min + (v.distance_mult_max - v.distance_mult_min) * near
}

/// What one thing makes and uses, by how much a side whose economy stands
/// at `balance` needs it. A packed building counts what it unpacks into,
/// if that's worth more.
fn brings(ego: &Ego, world: &World, balance: &crate::Balance, one: &One) -> f32 {
    let own = economic(ego, world, balance, &[one.template]);
    match one.unpacks {
        Some(building) => own.max(economic(ego, world, balance, &[building])),
        None => own,
    }
}

/// What the computer player's own and its enemies' strength in the region
/// holding `at` make of what a thing there brings
/// (`computer-players#worth-enemy-strength`).
fn enemy_factor(ego: &Ego, picture: &Picture, at: [f32; 2]) -> f32 {
    let Some(region) = picture.region(at) else {
        return 1.0;
    };
    let own = picture.owned[region];
    let enemy = picture.enemy[region] + picture.enemy_static[region];
    strength_factor(&ego.goal_engine.actor_value, own, enemy)
}

/// What a thing brings is multiplied by where its own side has `own`
/// strength and its enemies `enemy`.
pub(super) fn strength_factor(v: &tgdata::sai::ActorValue, own: f32, enemy: f32) -> f32 {
    if own > 0.0 {
        let share = (1.0 - v.enemy_influence_mult * enemy / own).max(v.min_influence_factor);
        libm::powf(share, v.influence_exponent)
    } else if enemy > 0.0 {
        v.min_influence_factor
    } else {
        1.0
    }
}

/// The economic worth of the computer player's own things that need supply
/// within reach of a source weighed at its spot: for one of `side`'s that
/// gives supply, when `side` is the computer player's or an ally's
/// (`computer-players#supplied-buildings-worth`).
fn supplied(ego: &Ego, picture: &Picture, side: u32, one: &One) -> f32 {
    let world = picture.world;
    let player = picture.player;
    let range = (world.rules.supplies.get(one.template)).map_or(0.0, |s| s.range);
    let (Some(at), true) = (one.at, range > 0.0) else {
        return 0.0;
    };
    if side != player && !world.sides.friendly(player, side) {
        return 0.0;
    }
    let buildings = (picture.buildings.iter()).map(|&b| Piece::Building(b));
    let organizations = (picture.organizations.iter()).map(|&r| Piece::Organization(r));
    let mut out = 0.0;
    for piece in buildings.chain(organizations) {
        let template = match piece {
            Piece::Building(b) => &world.buildings[b].template,
            Piece::Organization(r) => &world.organizations[r].template,
        };
        if one.own.contains(&piece) || !world.economy_of(template).supply_required {
            continue;
        }
        let there = world.middle(piece);
        if crate::distance(there, at) >= range {
            continue;
        }
        // A source yet to be built counts only what's going without.
        if !one.standing && world.supplied(player, there) {
            continue;
        }
        out += worth(
            ego,
            picture,
            player,
            Parts::ECONOMIC,
            &things(picture, piece),
        );
    }
    out
}

/// One thing's strength, as a computer player values it: by its
/// template's combat value for one that can move, or one weighed nowhere
/// (`computer-players#mobile-military-worth`),
/// else by its strength as it stands.
fn military(ego: &Ego, world: &World, one: &One) -> f32 {
    let v = &ego.goal_engine.actor_value;
    let value = match one.mobile || one.at.is_none() {
        true => world.template_value(one.template),
        false => one.strength,
    };
    value * v.military_cv_mult * v.military_value_scaling_mult
}

/// The things a piece is weighed as: a building; or an organization's own
/// template at its centre and each of its members at its own spot, a
/// single unit as just the one.
pub(super) fn things<'w>(picture: &Picture<'w>, piece: Piece) -> Vec<One<'w>> {
    let world = picture.world;
    match piece {
        Piece::Building(b) => {
            let building = &world.buildings[b];
            let mut own = vec![piece];
            let settlement = world.settlement_of(b).and_then(|s| world.centre_of(s));
            own.extend(settlement.map(Piece::Building));
            vec![One {
                template: &building.template,
                unpacks: None,
                at: Some(building.position),
                mobile: false,
                strength: super::picture::combat_value(world, piece),
                standing: building.standing(),
                own,
            }]
        }
        Piece::Organization(r) => {
            let o = &world.organizations[r];
            let unpacks = o.unpacks.as_ref().map(|u| &u.building.template);
            let survivors: Vec<usize> = world.survivors(r).collect();
            let units = &o.units;
            let lone = matches!(&units[..], [u] if world.units[*u].template == o.template);
            let mut out = Vec::new();
            if !lone {
                out.push(One {
                    template: &o.template,
                    unpacks,
                    at: Some(world.centre(r)),
                    mobile: true,
                    strength: 0.0,
                    standing: true,
                    own: vec![piece],
                });
            }
            for u in survivors {
                out.push(One {
                    unpacks: unpacks.filter(|_| lone),
                    ..unit(world, u)
                });
            }
            out
        }
    }
}

/// The unit at `u` weighed on its own, at its spot.
pub(super) fn unit(world: &World, u: usize) -> One<'_> {
    let unit = &world.units[u];
    let t = crate::Target::Unit(u);
    One {
        template: &unit.template,
        unpacks: None,
        at: Some(unit.position),
        mobile: unit.speed_max > 0.0,
        strength: world.target_value(t) * world.health_share(t).unwrap_or(1.0),
        standing: true,
        own: vec![Piece::Organization(unit.organization)],
    }
}

/// A building of `template` weighed for building, at `at` if it has a
/// spot yet.
pub(super) fn to_build<'a>(world: &World, template: &'a Id, at: Option<[f32; 2]>) -> One<'a> {
    One {
        template,
        unpacks: None,
        at,
        mobile: false,
        strength: world.template_value(template),
        standing: false,
        own: Vec::new(),
    }
}

/// What `templates`' production less upkeep is worth to a side whose
/// economy stands at `balance`.
fn economic(ego: &Ego, world: &World, balance: &crate::Balance, templates: &[&Id]) -> f32 {
    let mut made = crate::economy::Amounts::default();
    for t in templates {
        if let Some(e) = world.rules.economies.get(*t) {
            for (r, a) in e.production.iter() {
                made.set(r.as_str(), made.get(r.as_str()) + a);
            }
            for (r, a) in e.upkeep.iter() {
                made.set(r.as_str(), made.get(r.as_str()) - a);
            }
        }
    }
    made_worth(ego, world, balance, &made)
}

/// What a side whose economy stands at `balance` makes of gaining `made`
/// a minute.
pub(super) fn made_worth(
    ego: &Ego,
    world: &World,
    balance: &crate::Balance,
    made: &crate::economy::Amounts,
) -> f32 {
    let rules = &world.rules.economy;
    let management = &ego.goal_engine.resource_management;
    let mut out = 0.0;
    for (resource, amount) in made.nonzero() {
        let stockpiled = rules.stockpiled().any(|s| s == resource);
        let now = balance.net.get(resource.as_str());
        let need = management.need(resource.as_str(), stockpiled);
        out += need.worth(now, now + amount);
    }
    out
}

/// What a goal's preferences make of one company on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Preference {
    /// What they add.
    pub value: f32,
    /// What they multiply by for this company alone.
    pub multiplier: f32,
    /// The entries, by place, that it matches and that multiply once
    /// for the whole goal however many companies match them.
    pub once: u64,
}

impl Default for Preference {
    fn default() -> Self {
        Preference {
            value: 0.0,
            multiplier: 1.0,
            once: 0,
        }
    }
}

/// What goal kind `kind`'s preferences make of the organization at `r`.
pub(super) fn preference(ego: &Ego, world: &World, kind: &str, r: usize) -> Preference {
    let members: Vec<&Id> = world
        .survivors(r)
        .map(|u| &world.units[u].template)
        .collect();
    preference_of(ego, world, kind, &world.organizations[r].template, &members)
}

/// What goal kind `kind`'s preferences make of the building at `b`, which
/// they match as they would a company with no members.
pub(super) fn building_preference(ego: &Ego, world: &World, kind: &str, b: usize) -> Preference {
    preference_of(ego, world, kind, &world.buildings[b].template, &[])
}

/// What goal kind `kind`'s preferences make of a thing of template `own`
/// with `members`.
fn preference_of(ego: &Ego, world: &World, kind: &str, own: &Id, members: &[&Id]) -> Preference {
    let mut out = Preference::default();
    let Some(weights) = ego.goal_engine.weights(kind) else {
        return out;
    };
    for (i, p) in weights.actor_preference.iter().enumerate() {
        let fits = |t: &Id| matches(world, &[t], p.actor_ids.as_ref(), p.property_ids.as_ref());
        let own = fits(own);
        let count = members.iter().filter(|t| fits(t)).count();
        if !own && count == 0 {
            continue;
        }
        // The company and each of its members that match.
        let each = own as i32 + count as i32;
        out.value += match p.count_value_once_per_company {
            true => p.value,
            false => p.value * each as f32,
        };
        match (
            p.count_multiplier_once_per_goal,
            p.count_multiplier_once_per_company,
        ) {
            // Past the mask's width an entry counts once per company
            // instead, which no data comes near.
            (true, _) if i < 64 => out.once |= 1 << i,
            (true, _) | (false, true) => out.multiplier *= p.multiplier,
            (false, false) => out.multiplier *= libm::powf(p.multiplier, each as f32),
        }
    }
    out
}

/// What a goal kind's `weights` multiply by once for the whole goal, its
/// companies having matched the entries in `once`.
pub(super) fn goal_multiplier(weights: Option<&GoalPriority>, once: u64) -> f32 {
    let Some(weights) = weights else {
        return 1.0;
    };
    (weights.actor_preference.iter().enumerate())
        .filter(|&(i, _)| i < 64 && once & (1 << i) != 0)
        .map(|(_, p)| p.multiplier)
        .product()
}

/// What travelling `seconds` on average to a goal leaves of its worth.
pub(super) fn travel_factor(ego: &Ego, seconds: f32) -> f32 {
    let t = &ego.goal_engine.travel_time;
    let share = (1.0 - 0.8 * seconds / t.max_travel_time.max(f32::MIN_POSITIVE)).max(0.2);
    libm::powf(share, t.travel_time_exponent)
}

/// How far the organization at `r` is from region `to`, over the regions'
/// travel distances, or `None` when there's no way there. One already
/// `held` to a goal there stays on it: it's as far as the region it can
/// reach nearest there, or no way at all from ground of another kind
/// ([computer-players#travel-distance]).
///
/// [computer-players#travel-distance]: ../../../../docs/spec/computer-players.toml
pub(super) fn distance_to(picture: &Picture, r: usize, to: usize, held: bool) -> Option<f32> {
    let from = picture.region_of(r)?;
    let travel = picture.travel(from);
    if travel[to].is_finite() {
        return Some(travel[to]);
    }
    if !held {
        return None;
    }
    let regions = &picture.world.regions;
    if regions.kind(from) != regions.kind(to) {
        return Some(0.0);
    }
    let gap = |g: usize| crate::distance(picture.centre(g), picture.centre(to));
    (travel.iter().enumerate())
        .filter(|(_, d)| d.is_finite())
        .min_by(|&(a, _), &(b, _)| gap(a).total_cmp(&gap(b)))
        .map(|(_, &d)| d)
}

/// Seconds the organization at `r` takes over `distance`, or `None` for one
/// that can't move ([computer-players#travel-speed]).
///
/// [computer-players#travel-speed]: ../../../../docs/spec/computer-players.toml
pub(super) fn travel_time(world: &World, r: usize, distance: f32) -> Option<f32> {
    let speed = world.unhurried_speed(r);
    (speed > 0.0).then_some(distance / speed)
}
