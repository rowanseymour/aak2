//! The goals that look after what a side has: repairing its and its
//! allies' buildings, packing those left out of supply, and selling or
//! disbanding what it no longer wants.

use std::collections::HashMap;

use tgdata::Amounts;
use tgdata::sai::Destroy;

use super::fighting::piece_worth;
use super::flares::mend_on;
use super::liking;
use super::liking::Parts;
use super::picture::{Picture, combat_value};
use super::planner::{Goal, Key, Planner, Work};
use crate::{Command, Piece, World};

/// What it keeps of each of its own things from think to think.
#[derive(Debug, Default)]
pub(super) struct Memory {
    held: HashMap<Piece, Held>,
}

/// One of its things, as it last saw it.
#[derive(Debug)]
struct Held {
    /// The game time it last came to it, from which how long it's held it
    /// runs.
    since: f32,
    /// For a building, the game time it last changed hands at, to tell when it
    /// changes again; and whether it stood finished, or for an
    /// organization whether it was packed up rather than unpacked, to tell
    /// when that comes about.
    captured: Option<f32>,
    finished: bool,
    /// Its own production less upkeep of each resource that isn't
    /// stockpiled, as it was when it came to it, less what selling it has
    /// since been weighed down by.
    production: Amounts,
}

impl Memory {
    /// The game time it came to `piece`, or last saw it finished, if it
    /// has it.
    pub fn held_since(&self, piece: Piece) -> Option<f32> {
        self.held.get(&piece).map(|h| h.since)
    }

    /// Notes the things of `player`'s that came to it since it last
    /// looked, and forgets those it no longer has.
    pub fn watch(&mut self, world: &World, player: u32) {
        let now = world.time;
        let mut unpacked: Vec<usize> = Vec::new();
        for (b, building) in world.buildings.iter().enumerate() {
            if building.gone() {
                continue;
            }
            unpacked.extend(building.unpacked_from);
            if building.owner != player {
                continue;
            }
            let piece = Piece::Building(b);
            let finished = !building.constructing && building.unpacking.is_none();
            match self.held.get_mut(&piece) {
                Some(held) if held.captured == building.captured => {
                    if finished && !held.finished {
                        held.since = now;
                    }
                    held.finished = finished;
                }
                // New to it, or taken back.
                _ => {
                    let production = own_production(world, &building.template);
                    let held = Held {
                        since: now,
                        captured: building.captured,
                        finished,
                        production,
                    };
                    self.held.insert(piece, held);
                }
            }
        }
        for r in 0..world.organizations.len() {
            if !super::picture::ours(world, player, r) {
                continue;
            }
            let piece = Piece::Organization(r);
            // A truck that packing makes is new to it.
            let packed = !unpacked.contains(&r);
            let held = (self.held.entry(piece)).or_insert_with(|| Held {
                since: now,
                captured: None,
                finished: packed,
                production: Amounts::default(),
            });
            if packed && !held.finished {
                held.since = now;
            }
            held.finished = packed;
        }
        self.held.retain(|&p, _| match p {
            Piece::Building(b) => {
                let building = &world.buildings[b];
                building.owner == player && !building.gone()
            }
            Piece::Organization(r) => super::picture::ours(world, player, r),
        });
    }

    /// Seconds it's held `piece`, from when it was last made, finished,
    /// unpacked or taken.
    fn seconds_held(&self, world: &World, piece: Piece) -> f32 {
        let since = self.held.get(&piece).map_or(world.time, |h| h.since);
        world.time - since
    }
}

/// What `template` makes less what it keeps up, of each resource that
/// isn't stockpiled.
fn own_production(world: &World, template: &tgdata::Id) -> Amounts {
    let e = world.economy_of(template);
    let rules = &world.rules.economy;
    let mut out = Amounts::default();
    for (r, a) in e
        .production
        .nonzero()
        .chain(e.upkeep.nonzero().map(|(r, a)| (r, -a)))
    {
        if !rules.stockpiled().any(|s| s == r) {
            out.set(r.as_str(), out.get(r.as_str()) + a);
        }
    }
    out
}

pub(super) fn goals(planner: &mut Planner, picture: &Picture) -> Vec<Goal> {
    let mut out = repair(planner, picture);
    out.extend(pack(planner, picture));
    out.extend(destroy(planner, picture));
    out
}

/// A goal for each damaged building of its side or an ally's, sites
/// still going up among them, for one of its builders to repair.
fn repair(planner: &mut Planner, picture: &Picture) -> Vec<Goal> {
    let world = picture.world;
    let ego = planner.held_ego();
    let mut out = Vec::new();
    for (b, building) in world.buildings.iter().enumerate() {
        let theirs = match building.owner == picture.player {
            true => picture.buildings.contains(&b),
            false => building.standing() && world.sides.friendly(picture.player, building.owner),
        };
        if !theirs {
            continue;
        }
        let target = crate::Target::Building(b);
        let health = world.health_share(target).unwrap_or(1.0);
        if health >= 1.0 {
            continue;
        }
        let piece = Piece::Building(b);
        let priority = piece_worth(&ego, picture, piece, Parts::KEPT) * (1.0 - health)
            + mend_on(planner.flares.heeded(), piece);
        out.push(Goal {
            key: Key::Repair(b),
            priority,
            cost: 0.0,
            work: Work::Repair {
                piece,
                at: building.position,
            },
        });
    }
    out
}

/// A goal for each of its buildings that needs supply and stands out of
/// it, to pack it up and take it back in.
fn pack(planner: &mut Planner, picture: &Picture) -> Vec<Goal> {
    let world = picture.world;
    if !supply_somewhere(world, picture.player) {
        return Vec::new();
    }
    let priority = planner
        .ego()
        .goal_engine
        .packing
        .pack_out_of_supply_priority;
    let mut out = Vec::new();
    for &b in &picture.buildings {
        let building = &world.buildings[b];
        let needs = world.economy_of(&building.template).supply_required;
        let packs = world.rules.packing.contains_key(&building.template);
        if !packs || !needs || world.supplied(picture.player, building.position) {
            continue;
        }
        out.push(Goal {
            key: Key::Pack(b),
            priority,
            cost: 0.0,
            work: Work::Order(Command::Pack { building: b }),
        });
    }
    out
}

/// Whether `player` or an ally has a source of supply standing, one that
/// isn't a relay, whatever it's doing.
fn supply_somewhere(world: &World, player: u32) -> bool {
    (world.buildings.iter().enumerate()).any(|(b, building)| {
        !building.gone()
            && !building.constructing
            && world.shares_supply(player, building.owner)
            && world.supply_of(b).is_some_and(|s| !s.relay)
    })
}

/// How it would be rid of a thing.
#[derive(Clone, Copy)]
enum Riddance {
    Sell(usize),
    Disband(usize),
}

/// A goal for each of its things it could sell or disband now, which
/// it carries out only once what the thing's worth to it, or to the
/// enemy, outweighs keeping it.
fn destroy(planner: &mut Planner, picture: &Picture) -> Vec<Goal> {
    let world = picture.world;
    let ego = planner.held_ego();
    let d = &ego.goal_engine.destroy;
    let trouble = in_trouble(picture, d);
    let sold = (picture.buildings.iter().copied())
        .filter(|&b| world.may_sell(picture.player, b).is_ok())
        .map(Riddance::Sell);
    let disbanded = (picture.organizations.iter().copied())
        .filter(|&r| world.may_disband(picture.player, r).is_ok())
        .map(Riddance::Disband);
    let mut out = Vec::new();
    for riddance in sold.chain(disbanded).collect::<Vec<_>>() {
        let piece = match riddance {
            Riddance::Sell(b) => Piece::Building(b),
            Riddance::Disband(r) => Piece::Organization(r),
        };
        let cv = combat_value(world, piece);
        let things = liking::things(picture, piece);
        let worth = liking::worth(&ego, picture, picture.player, Parts::ALL, &things);
        let mut economic = -worth * d.economic_value_mult;
        if economic > 0.0 && !trouble {
            economic = 0.0;
        }
        if let Riddance::Sell(b) = riddance
            && trouble
        {
            economic += sale(planner, picture, d, b, cv);
        }
        let denial = denial(planner, picture, d, riddance, piece, cv);
        let priority = d.base_priority + planner.fuzz(d.fuzzy_factor) + economic + denial;
        let work = match riddance {
            Riddance::Sell(b) => Work::Order(Command::Sell { building: b }),
            Riddance::Disband(r) => Work::Order(Command::Disband { organization: r }),
        };
        out.push(Goal {
            key: Key::Destroy(piece),
            priority,
            cost: 0.0,
            work,
        });
    }
    out
}

/// Whether its economy is in trouble: for a stockpiled resource, its
/// income is too low, its stockpile is all but spent, or will be soon.
fn in_trouble(picture: &Picture, d: &Destroy) -> bool {
    let world = picture.world;
    // Money is the one stockpile a side keeps.
    let stock = world.stockpile(picture.player);
    (world.rules.economy.stockpiled()).any(|s| {
        let net = picture.balance.net.get(s.as_str());
        net < d.min_stockpilable_income
            || stock < d.min_stockpile
            || stock + net * d.min_seconds_solvency / 60.0 < 0.0
    })
}

/// What selling the building at `b`, of combat value `cv`, is worth to an
/// economy in trouble.
fn sale(planner: &mut Planner, picture: &Picture, d: &Destroy, b: usize, cv: f32) -> f32 {
    let world = picture.world;
    let template = &world.buildings[b].template;
    let e = world.economy_of(template);
    if e.production.nonzero().next().is_none() && e.upkeep.nonzero().next().is_none() {
        return 0.0;
    }
    let Some(held) = planner.keeping.held.get_mut(&Piece::Building(b)) else {
        return 0.0;
    };
    let rules = &world.rules.economy;
    let net = &picture.balance.net;
    let others: Vec<&tgdata::Id> = (rules.resources.iter())
        .map(|r| &r.id)
        .filter(|r| !rules.stockpiled().any(|s| s == *r))
        .collect();
    let short = (others.iter()).any(|r| {
        net.get(r.as_str()) - held.production.get(r.as_str()) < d.sale_resource_income_min
    });
    let cost = world.site_cost(template);
    if short || cost <= 0.0 {
        return 0.0;
    }
    let mut value = d.sale_base_value + cost * d.sale_price_multiplier + cv * d.sale_cv_mult;
    for r in others {
        let excess = net.get(r.as_str()) - d.sale_resource_income_max;
        let mut p = held.production.get(r.as_str());
        if excess > 0.0 {
            p -= excess;
            held.production.set(r.as_str(), p);
        }
        if p > 0.0 {
            value += d.sale_resource_income_mult * p;
        }
    }
    value.max(0.0)
}

/// What keeping `piece`, newly held where the enemy is stronger, from the
/// enemy is worth.
fn denial(
    planner: &Planner,
    picture: &Picture,
    d: &Destroy,
    riddance: Riddance,
    piece: Piece,
    cv: f32,
) -> f32 {
    let world = picture.world;
    let at = match piece {
        Piece::Building(b) => world.buildings[b].position,
        Piece::Organization(r) => world.centre(r),
    };
    let Some(region) = picture.region(at) else {
        return 0.0;
    };
    let (advantage, most, exponent, top, cv_mult) = match riddance {
        Riddance::Sell(_) => (
            d.denial_sale_min_cv_advantage,
            d.denial_sale_max_time_owned,
            d.denial_sale_exponent,
            d.denial_sale_max_priority,
            d.denial_sale_cv_mult,
        ),
        Riddance::Disband(_) => (
            d.denial_raze_min_cv_advantage,
            d.denial_raze_max_time_owned,
            d.denial_raze_exponent,
            d.denial_raze_max_priority,
            d.denial_raze_cv_mult,
        ),
    };
    let enemy = picture.enemy[region] + picture.enemy_static[region];
    let held = planner.keeping.seconds_held(world, piece);
    if enemy <= picture.owned[region] * advantage || held > most || most <= 0.0 {
        return 0.0;
    }
    (libm::powf((most - held) / most, exponent) * top - cv * cv_mult).max(0.0)
}
