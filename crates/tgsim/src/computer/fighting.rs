//! The goals that fight: attacking and defending regions, recovering
//! hurt units and exploring; and the reactions between plans.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use tgdata::sai::Ego;

use super::flares::{Asks, Heeded, mend_on, strongest};
use super::liking::Parts;
use super::picture::{
    self, Known, Picture, combat_value, counted, health_share, morale_share, ours,
};
use super::planner::{Approach, Goal, Key, Member, Planner, STILL_HEADED, Wanted, Work};
use super::{choosing, learning, liking};
use crate::{Command, Order, Piece, Relation, Seen, World};

/// What an organization has had since it was put on the goal it serves, if
/// anything that counts ([computer-players#recover-orders-counted]).
///
/// [computer-players#recover-orders-counted]: ../../../../docs/spec/computer-players.toml
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Told {
    /// Its goal's orders.
    Orders,
    /// A target from reacting.
    Target,
    /// Its recover orders before any of its goal's, which marks it as
    /// retreating, with its members' ids as last looked at, a replacement
    /// having an id of its own ([computer-players#retreat-mark]).
    ///
    /// [computer-players#retreat-mark]: ../../../../docs/spec/computer-players.toml
    Recover(Vec<u32>),
}

/// What its fighting goals and reactions keep from think to think.
#[derive(Debug, Default)]
pub(super) struct Memory {
    /// Where each organization it's sent to recover is headed, and the
    /// supply provider it chose that place round.
    recovering_at: HashMap<usize, ([f32; 2], usize)>,
    /// The region each explore goal last chose.
    exploring: HashMap<Key, usize>,
    /// What each organization has had on the goal it serves.
    told: HashMap<usize, Told>,
    /// The goals that look for units to send to recover between plans too
    /// ([computer-players#recover-while-reacting]).
    ///
    /// [computer-players#recover-while-reacting]: ../../../../docs/spec/computer-players.toml
    looking: HashSet<Key>,
    /// The recover orders those goals gave, which go out ahead of the next
    /// plan's ([computer-players#recover-orders-held]).
    ///
    /// [computer-players#recover-orders-held]: ../../../../docs/spec/computer-players.toml
    held: Vec<Command>,
    /// Each region's influence, its side's own and its enemies', as its
    /// strength picture last had it.
    strength: Vec<(f32, f32)>,
    /// How many of the map's sides, in its order, reach the last to have
    /// had a thing that can't move in each region.
    fixed_sides: HashMap<usize, usize>,
}

impl Memory {
    /// Whether the organization at `r` is marked as retreating.
    pub fn retreating(&self, r: usize) -> bool {
        matches!(self.told.get(&r), Some(Told::Recover(_)))
    }

    /// Marks the organization at `r` as retreating.
    pub fn mark(&mut self, world: &World, r: usize) {
        self.told.insert(r, recovering(world, r));
    }

    /// Where the organization at `r` last chose to recover.
    pub fn recovering_at(&self, r: usize) -> Option<[f32; 2]> {
        self.recovering_at.get(&r).map(|&(at, _)| at)
    }

    /// What the organization at `r` has had on its goal.
    pub fn had(&self, r: usize) -> Option<&Told> {
        self.told.get(&r)
    }

    /// Has the organization at `r` have had nothing on its goal, as it
    /// leaves one or is put on one.
    pub fn forget(&mut self, r: usize) {
        self.told.remove(&r);
    }

    /// Takes what each organization has had once a plan has given its
    /// orders.
    pub fn told(&mut self, told: HashMap<usize, Told>) {
        self.told = told;
    }

    /// Forgets what organizations not among `organizations` have had.
    pub fn keep_told(&mut self, organizations: &[usize]) {
        self.told.retain(|r, _| organizations.contains(r));
    }

    /// Forgets the goals looking between plans that are no more: a region's
    /// lasts the match, a truck's as long as it does, and one on a thing
    /// while it's among `goals`.
    pub fn keep_looking(&mut self, picture: &Picture, goals: &[Goal]) {
        self.looking.retain(|key| match key {
            Key::Unpack(r) => picture.organizations.contains(r),
            Key::AttackThing(_) => goals.iter().any(|g| g.key == *key),
            _ => true,
        });
    }

    /// Whether a recover order waits for the organization at `r`, so what
    /// it's doing now won't last past the next plan unless ordered again.
    pub fn holds(&self, r: usize) -> bool {
        (self.held.iter()).any(|c| c.organization() == Some(r))
    }

    /// Takes the recover orders waiting for a plan.
    pub fn take_held(&mut self) -> Vec<Command> {
        std::mem::take(&mut self.held)
    }

    /// Keeps each region's influence, its side's own and its enemies',
    /// mobile and static, for its reactions until the picture's next
    /// refresh.
    pub fn remember_strength(&mut self, picture: &Picture) {
        self.strength = (0..picture.owned.len())
            .map(|g| (picture.owned[g], picture.enemy[g] + picture.enemy_static[g]))
            .collect();
    }

    /// Notes which sides have things that can't move in each region now.
    pub fn note_fixed(&mut self, world: &World) {
        let buildings = (0..world.buildings.len())
            .filter(|&b| world.buildings[b].standing())
            .map(Piece::Building);
        let organizations = (0..world.organizations.len())
            .filter(|&r| counted(world, r) && picture::fixed(world, r))
            .map(Piece::Organization);
        for piece in buildings.chain(organizations) {
            let owner = world.piece_owner(piece);
            let side = world.sides.players.iter().position(|p| p.id == owner);
            let region = world.regions.at(world.middle(piece));
            if let (Some(side), Some(region)) = (side, region) {
                let sides = self.fixed_sides.entry(region).or_default();
                *sides = (*sides).max(side + 1);
            }
        }
    }

    /// How many of the map's sides, in its order, weigh what's in `region`:
    /// those up to the last to have had a thing that can't move there.
    fn fixed_sides(&self, region: usize) -> usize {
        self.fixed_sides.get(&region).copied().unwrap_or(0)
    }

    /// Keeps the region each explore goal carried out this think chose,
    /// forgetting those of the rest.
    pub fn explored(&mut self, chosen: HashMap<Key, usize>) {
        self.exploring = chosen;
    }

    /// Lets go of its explore goals on a change of mood, which remakes
    /// them: they forget their regions ([computer-players#mood-change]).
    ///
    /// [computer-players#mood-change]: ../../../../docs/spec/computer-players.toml
    pub fn new_mood(&mut self) {
        self.exploring.clear();
    }

    /// The region explore goal `key` last chose.
    #[cfg(test)]
    pub fn exploring(&self, key: Key) -> Option<usize> {
        self.exploring.get(&key).copied()
    }
}

pub(super) fn goals(planner: &mut Planner, picture: &Picture) -> Vec<Goal> {
    let mut out = attack(planner, picture);
    out.extend(attack_things(planner, picture));
    out.extend(defend(planner, picture));
    out.extend(defend_things(planner, picture));
    out.extend(recover(planner, picture));
    out.extend(explore(planner, picture));
    out
}

/// What a thing is worth with the `parts` its use weighs, reckoned by
/// its own side's income, and how much the mood likes its kind.
pub(super) fn piece_worth(ego: &Ego, picture: &Picture, piece: Piece, parts: Parts) -> f32 {
    let side = picture.world.piece_owner(piece);
    let things = liking::things(picture, piece);
    liking::worth(ego, picture, side, parts, &things)
        + liking::priority(ego, picture, &picture.templates(piece), true)
}

/// How much strength a fight in `region` wants, by the mood's curve for
/// attacking or defending, and how much is there before any unit is put
/// on it: its own ([computer-players#strength-assigned]) and, for a
/// region's goal rather than a `thing`'s, its allies'
/// ([computer-players#allies-strength-counted]).
///
/// [computer-players#strength-assigned]: ../../../../docs/spec/computer-players.toml
/// [computer-players#allies-strength-counted]: ../../../../docs/spec/computer-players.toml
pub(super) fn wanted(
    ego: &Ego,
    picture: &Picture,
    region: usize,
    attack: bool,
    thing: bool,
) -> Wanted {
    let engine = &ego.goal_engine;
    let curve = if attack {
        &engine.offensive_cv
    } else {
        &engine.defensive_cv
    };
    let enemy = picture.enemy[region] + picture.enemy_static[region];
    let target = curve
        .min_cv_to_assign
        .max(enemy * curve.cv_advantage_target);
    let given = match !attack && (thing || curve.count_static_cv) {
        true => picture.owned_static[region],
        false => 0.0,
    };
    // An ally's buildings count nothing towards an attack.
    let allied = match (thing, attack) {
        (true, _) => 0.0,
        (false, true) => picture.allied[region],
        (false, false) => picture.allied[region] + picture.allied_static[region],
    };
    Wanted {
        target,
        enough: target * curve.cv_advantage_max,
        exponent: curve.cv_exponent_under_target,
        over: curve.cv_max_mult_over_target,
        given,
        allied,
    }
}

/// A goal for each region holding enemy things it knows of, aimed at the
/// one worth most there ([computer-players#region-attack-target]): units
/// go onto one it sees, and to the region's centre for one it only
/// remembers. A target in a city is attacked where it stands
/// ([computer-players#region-attack-city-target]).
///
/// [computer-players#region-attack-target]: ../../../../docs/spec/computer-players.toml
/// [computer-players#region-attack-city-target]: ../../../../docs/spec/computer-players.toml
fn attack(planner: &mut Planner, picture: &Picture) -> Vec<Goal> {
    let ego = planner.ego();
    let mut best: BTreeMap<usize, (f32, [f32; 2], Approach)> = BTreeMap::new();
    for known in &picture.known {
        let Some(region) = picture.region(known.at) else {
            continue;
        };
        let worth = piece_worth(ego, picture, known.piece, Parts::TARGET);
        let (at, approach) = match known.seen {
            true => (known.at, Approach::Onto(known.piece)),
            false => (picture.centre(region), Approach::Move),
        };
        if best.get(&region).is_none_or(|(w, ..)| worth > *w) {
            best.insert(region, (worth, at, approach));
        }
    }
    let linked = ego.goal_engine.combat.linked_region_distance;
    let flared: Vec<&Heeded> = (planner.flares.heeded().iter())
        .filter(|f| f.asks == Asks::Attack)
        .collect();
    let world = picture.world;
    (best.into_iter())
        .map(|(region, (worth, to, approach))| {
            let steps = match flared.is_empty() {
                true => Vec::new(),
                false => world.regions.steps(region),
            };
            let near = (flared.iter().copied()).filter(|f| {
                f.region
                    .and_then(|g| steps.get(g).copied().flatten())
                    .is_some_and(|s| s <= linked)
            });
            Goal {
                key: Key::Attack(region),
                priority: worth + strongest(near),
                cost: 0.0,
                work: Work::Force {
                    region,
                    to,
                    attack: true,
                    approach,
                    strength: wanted(ego, picture, region, true, false),
                },
            }
        })
        .collect()
}

/// A goal for each region holding its or its allies' things that can't
/// move, weighed by the threat to them
/// ([computer-players#region-defend-priority]), and sending units to the
/// one it finds most worth defending, or where there's none, to the
/// strongest flare ([computer-players#region-defend-flares]).
///
/// [computer-players#region-defend-priority]: ../../../../docs/spec/computer-players.toml
/// [computer-players#region-defend-flares]: ../../../../docs/spec/computer-players.toml
fn defend(planner: &mut Planner, picture: &Picture) -> Vec<Goal> {
    planner.fighting.note_fixed(picture.world);
    let ego = planner.ego();
    let combat = &ego.goal_engine.combat;
    let d = &combat.defend_priority;
    let ally = combat.teamwork.defend_friendly_kingdom_actor_multiplier;
    let world = picture.world;
    // Each side's most valuable thing in each region.
    let mut things: BTreeMap<usize, HashMap<u32, (Piece, f32)>> = BTreeMap::new();
    for piece in defended(picture) {
        let Some(region) = picture.region(world.middle(piece)) else {
            continue;
        };
        let worth = libm::powf(
            piece_worth(ego, picture, piece, Parts::MILITARY).max(0.0),
            d.economic_value_exponent,
        ) * d.economic_value_multiplier;
        let best = things.entry(region).or_default();
        let best = best
            .entry(world.piece_owner(piece))
            .or_insert((piece, worth));
        if worth > best.1 {
            *best = (piece, worth);
        }
    }
    // Defend flares on places and things that can't move feed their own
    // region's goal, and bring it alive where it has nothing to defend.
    let mut flared: BTreeMap<usize, Vec<&Heeded>> = BTreeMap::new();
    for f in planner.flares.heeded() {
        let mobile = matches!(f.on, Some(Piece::Organization(r)) if !picture::fixed(world, r));
        if f.asks != Asks::Defend || mobile {
            continue;
        }
        if let Some(region) = f.region {
            flared.entry(region).or_default().push(f);
        }
    }
    let mut regions: Vec<usize> = things.keys().chain(flared.keys()).copied().collect();
    regions.sort_unstable();
    regions.dedup();
    let enemy = learning::enemy_values(picture);
    let mut out = Vec::new();
    for region in regions {
        let flares = flared.get(&region).map_or(&[][..], Vec::as_slice);
        let (priority, piece) = things.get(&region).map_or((0.0, None), |things| {
            let mut threat = threat(picture, d, region);
            threat.factor *=
                (planner.learning).defend_factor(picture, region, &enemy, &ego.learning);
            let friends = (world.sides.players.iter())
                .take(planner.fighting.fixed_sides(region))
                .filter(|p| world.sides.friendly(picture.player, p.id))
                .map(|p| {
                    let share = if p.id == picture.player { 1.0 } else { ally };
                    (things.get(&p.id).copied(), share)
                });
            most_worth_defending(friends, &threat)
        });
        let flare = (flares.iter()).max_by(|a, b| a.priority.total_cmp(&b.priority));
        // What comes to nothing isn't something to defend.
        let to = match (piece.filter(|_| priority > 0.0), flare) {
            (Some(piece), _) => world.middle(piece),
            (None, Some(f)) => f.at,
            (None, None) => continue,
        };
        out.push(Goal {
            key: Key::Defend(region),
            priority: priority + strongest(flares.iter().copied()),
            cost: 0.0,
            work: Work::Force {
                region,
                to,
                attack: false,
                approach: Approach::Move,
                strength: wanted(ego, picture, region, false, false),
            },
        });
    }
    out
}

/// What a region's threat makes of the worth of what's there.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Threat {
    added: f32,
    factor: f32,
}

/// The priority of defending a region, before flares, and the thing there
/// to defend, from each of `friends` in the map's order of sides: its most
/// valuable thing there, if any, with what that's worth, and its share of
/// the priority. Each side weighs the threat again on what those before it
/// came to ([computer-players#region-defend-side-by-side]).
///
/// [computer-players#region-defend-side-by-side]: ../../../../docs/spec/computer-players.toml
fn most_worth_defending(
    friends: impl Iterator<Item = (Option<(Piece, f32)>, f32)>,
    threat: &Threat,
) -> (f32, Option<Piece>) {
    let (mut priority, mut chosen) = (0.0, None);
    for (thing, share) in friends {
        if let Some((piece, worth)) = thing.filter(|&(_, worth)| worth > priority) {
            (priority, chosen) = (worth, Some(piece));
        }
        if priority > 0.0 {
            priority = (priority + threat.added) * threat.factor * share;
        }
    }
    (priority, chosen)
}

/// The things a computer player defends: its own and its allies' that
/// can't move, buildings and regiments.
fn defended<'p>(picture: &'p Picture) -> impl Iterator<Item = Piece> + 'p {
    let world = picture.world;
    let allied =
        move |owner: u32| owner != picture.player && world.sides.friendly(picture.player, owner);
    let own = (picture.buildings.iter().map(|&b| Piece::Building(b))).chain(
        picture
            .organizations
            .iter()
            .map(|&r| Piece::Organization(r)),
    );
    let buildings = (0..world.buildings.len())
        .filter(move |&b| world.buildings[b].standing() && allied(world.buildings[b].owner))
        .map(Piece::Building);
    let organizations = (0..world.organizations.len())
        .filter(move |&r| counted(world, r) && allied(world.organizations[r].owner))
        .map(Piece::Organization);
    (own.chain(buildings).chain(organizations)).filter(move |&piece| match piece {
        Piece::Organization(r) => picture::fixed(world, r),
        Piece::Building(_) => true,
    })
}

/// The threat to `region`, but for what's been learnt.
fn threat(picture: &Picture, d: &tgdata::sai::DefendPriority, region: usize) -> Threat {
    let world = picture.world;
    let enemy = picture.enemy[region] + picture.enemy_static[region];
    let added = libm::powf(enemy, d.enemy_influence_exponent) * d.enemy_influence_multiplier
        + libm::powf(
            picture.enemy_border[region],
            d.enemy_border_influence_exponent,
        ) * d.enemy_border_influence_multiplier
        + libm::powf(
            picture.friendly_border[region],
            d.friendly_border_influence_exponent,
        ) * d.friendly_border_influence_multiplier;
    let centre = picture.centre(region);
    let threatened = (0..world.units.len()).any(|u| {
        let unit = &world.units[u];
        picture.seen_units[u]
            && unit.alive()
            && picture.enemy_of(world.organizations[unit.organization].owner)
            && crate::within(unit.position, centre, d.enemy_forces_threat_distance)
    });
    let mut factor = 1.0;
    if threatened {
        factor *= d.enemy_forces_bonus;
    }
    // However strong its own side is there: computer-players#defend-capture-risk
    if enemy > 0.0 {
        factor *= d.capture_risk_bonus;
    }
    Threat { added, factor }
}

/// A goal for each enemy thing flared for attack, by its allies since it
/// began or by itself, aimed at the thing where it was last known.
fn attack_things(planner: &mut Planner, picture: &Picture) -> Vec<Goal> {
    let ego = planner.ego();
    let mut flared: BTreeMap<Piece, Vec<&Heeded>> = BTreeMap::new();
    for f in planner.flares.heeded() {
        if let (Asks::Attack, Some(piece), true) = (f.asks, f.on, f.own_goal) {
            flared.entry(piece).or_default().push(f);
        }
    }
    let mut out = Vec::new();
    for (piece, flares) in flared {
        // Its own flare on a building it lost outlasts the building being
        // an enemy's.
        let world = picture.world;
        if world.left(piece) || !picture.enemy_of(world.piece_owner(piece)) {
            continue;
        }
        let known = picture.known.iter().find(|k| k.piece == piece);
        let worth = known.map_or(0.0, |_| piece_worth(ego, picture, piece, Parts::TARGET));
        let to = known.map_or(flares[0].at, |k| k.at);
        let Some(region) = picture.region(to) else {
            continue;
        };
        out.push(Goal {
            key: Key::AttackThing(piece),
            priority: strongest(flares.iter().copied()) + worth,
            cost: 0.0,
            work: Work::Force {
                region,
                to,
                attack: true,
                approach: Approach::Attack,
                strength: wanted(ego, picture, region, true, true),
            },
        });
    }
    out
}

/// A goal for each unit that can move its allies flared for defence since
/// it began, sending units to it: worth the flares on it alone
/// ([computer-players#thing-defend-goal]).
///
/// [computer-players#thing-defend-goal]: ../../../../docs/spec/computer-players.toml
fn defend_things(planner: &mut Planner, picture: &Picture) -> Vec<Goal> {
    let ego = planner.ego();
    let world = picture.world;
    let mut flared: BTreeMap<usize, Vec<&Heeded>> = BTreeMap::new();
    for f in planner.flares.heeded() {
        if let (Asks::Defend, Some(Piece::Organization(r))) = (f.asks, f.on) {
            flared.entry(r).or_default().push(f);
        }
    }
    let mut out = Vec::new();
    for (r, flares) in flared {
        let starts = flares.iter().any(|f| f.own_goal);
        if !starts || world.destroyed(r) || picture::fixed(world, r) {
            continue;
        }
        let piece = Piece::Organization(r);
        let to = world.centre(r);
        let Some(region) = picture.region(to) else {
            continue;
        };
        out.push(Goal {
            key: Key::DefendThing(piece),
            priority: strongest(flares),
            cost: 0.0,
            work: Work::Force {
                region,
                to,
                attack: false,
                approach: Approach::Move,
                strength: wanted(ego, picture, region, false, true),
            },
        });
    }
    out
}

/// A goal for each hurt or shaken organization, fighting or not, to take
/// it back into supply ([computer-players#recover-priority]).
///
/// [computer-players#recover-priority]: ../../../../docs/spec/computer-players.toml
pub(super) fn recover(planner: &Planner, picture: &Picture) -> Vec<Goal> {
    (picture.organizations.iter())
        .map(|&r| Goal {
            key: Key::Recover(r),
            priority: recover_priority(planner, picture, r, planner.fighting.retreating(r)),
            cost: 0.0,
            work: Work::Recover { organization: r },
        })
        .filter(|goal| goal.priority > 0.0)
        .collect()
}

/// The priority of the organization at `r`'s recover goal, `marked` as
/// retreating or not, before the mood's weights: 0 for one that has none
/// ([computer-players#recover-priority]).
///
/// [computer-players#recover-priority]: ../../../../docs/spec/computer-players.toml
pub(super) fn recover_priority(
    planner: &Planner,
    picture: &Picture,
    r: usize,
    marked: bool,
) -> f32 {
    if !recovers(picture.world, r) {
        return 0.0;
    }
    let rec = &planner.ego().goal_engine.recover;
    let (health, morale) = (picture.health(r), picture.morale(r));
    let mut priority: f32 = 0.0;
    if health < rec.max_hp || (marked && health < 1.0) {
        priority = priority.max(rec.base_priority_hp * libm::powf(1.0 - health, rec.exponent_hp));
    }
    if morale < rec.max_morale || (marked && morale < 1.0) {
        priority =
            priority.max(rec.base_priority_morale * libm::powf(1.0 - morale, rec.exponent_morale));
    }
    if priority <= 0.0 {
        return 0.0;
    }
    priority + mend_on(planner.flares.heeded(), Piece::Organization(r))
}

/// The share of a provider's supply range the points tried for a unit to
/// recover at lie within: [computer-players#recover-place].
const RECOVER_REACH: f32 = 0.9;

/// How far apart the rings of spots a point to recover at is moved to,
/// and how many there are: [computer-players#recover-spot].
const RECOVER_SPOT_STEP: f32 = 2.0;
const RECOVER_SPOT_RINGS: u32 = 2;

/// The first spot, of `at` and rings round it, where the organization at
/// `r`'s leader alone could stand, on the same stretch of ground as it
/// and clear of buildings and scenery: units don't count.
fn recover_spot(world: &World, r: usize, at: [f32; 2]) -> Option<[f32; 2]> {
    let leader = &world.units[world.leading(r)];
    let (from, facing, domain) = (leader.position, leader.facing, leader.domain);
    crate::summons::rings(at, facing, RECOVER_SPOT_STEP, RECOVER_SPOT_RINGS).find(|&spot| {
        let shape = crate::delivery::spot(spot, facing, leader.shape);
        world.pathing.joined(domain, from, spot)
            && world.pathing.room_for(&shape, domain, world.obstacles())
    })
}

/// Where the organization at `r` goes to recover: the place it chose before
/// while that holds and it's not to choose `afresh`, else the best of points
/// round supply providers that are in its side's supply, nearness measured
/// from `sent_from`, the middle of the region of a goal it stays on that
/// sends it, or else from itself. With none, it routs if it's fighting, else
/// stops. Unless such a goal sends it, it stays where it is if it has no
/// place, is in supply and nothing's fighting it
/// ([computer-players#recover-place]).
///
/// [computer-players#recover-place]: ../../../../docs/spec/computer-players.toml
pub(super) fn recover_order(
    planner: &mut Planner,
    world: &World,
    player: u32,
    r: usize,
    afresh: bool,
    sent_from: Option<[f32; 2]>,
) -> Option<Command> {
    let o = &world.organizations[r];
    let fought = !o.engaged.is_empty();
    let placed = planner.fighting.recovering_at.contains_key(&r);
    if !placed && sent_from.is_none() && !fought && world.supplied(player, world.centre(r)) {
        return None;
    }
    let kept = (planner.fighting.recovering_at.get(&r).copied())
        .filter(|&(at, _)| !afresh && !fought && world.supplied(player, at));
    let from = sent_from.unwrap_or_else(|| world.centre(r));
    let chosen = kept.or_else(|| {
        let providers: Vec<(usize, f32)> = providers(world, player).collect();
        let rules = world.rules.morale_rules.recover;
        let fleeing = world.fleeing(r, from);
        let mut best: Option<(f32, ([f32; 2], usize))> = None;
        for (b, range) in providers {
            let around = world.buildings[b].position;
            for _ in 0..rules.supply_zone_candidates {
                let a = planner.chance() * std::f32::consts::TAU;
                let d = planner.chance() * RECOVER_REACH * range;
                let at = crate::at_angle(around, a, d);
                let Some(at) = recover_spot(world, r, at) else {
                    continue;
                };
                if !world.supplied(player, at) {
                    continue;
                }
                let score = world.place_score(&rules.scoring, &fleeing, at)
                    + planner.fuzz(rules.scoring.fuzziness);
                if score > 0.0 && best.is_none_or(|(s, _)| score > s) {
                    best = Some((score, (at, b)));
                }
            }
        }
        best.map(|(_, place)| place)
    });
    match chosen {
        Some((to, provider)) => {
            planner.fighting.recovering_at.insert(r, (to, provider));
            let headed = crate::within(world.destination(r), to, STILL_HEADED);
            (!headed || fought).then_some(Command::Run {
                organization: r,
                to,
                facing: None,
            })
        }
        None => {
            planner.fighting.recovering_at.remove(&r);
            match fought {
                true => Some(Command::Rout { organization: r }),
                false => Some(Command::Stop { organization: r }),
            }
        }
    }
}

/// The supply providers of `player`'s side or a friendly one that are
/// giving supply, with how far it reaches: where its units recover.
fn providers(world: &World, player: u32) -> impl Iterator<Item = (usize, f32)> + '_ {
    (0..world.buildings.len())
        .filter(move |&b| {
            let building = &world.buildings[b];
            building.standing()
                && building.supply.zone.is_some()
                && world.shares_supply(player, building.owner)
        })
        .filter_map(|b| Some((b, world.supply_range(b)?)))
}

/// Whether the organization at `r` can recover: its morale is critical,
/// or there's supply for it to go to ([computer-players#retreat]).
///
/// [computer-players#retreat]: ../../../../docs/spec/computer-players.toml
pub(super) fn can_recover(planner: &Planner, world: &World, player: u32, r: usize) -> bool {
    critical(planner, world, r) || providers(world, player).next().is_some()
}

/// Whether the organization at `r`'s morale is below critical.
fn critical(planner: &Planner, world: &World, r: usize) -> bool {
    morale_share(world, r) < planner.ego().goal_engine.recover.critical_morale
}

/// The mood's deep and air recon explore goals, each with the regions it
/// has a reason to explore. Its explorer is chosen first, like any goal's units
/// ([computer-players#explorer-choice]), and the region from these once
/// it has one ([`explore_region`]).
///
/// [computer-players#explorer-choice]: ../../../../docs/spec/computer-players.toml
fn explore(planner: &mut Planner, picture: &Picture) -> Vec<Goal> {
    let world = picture.world;
    if world.fog.setting == tgdata::FogSetting::None {
        return Vec::new();
    }
    let island = world.regions.main_island().to_vec();
    if island.is_empty() {
        return Vec::new();
    }
    let mut out = explore_kind(planner, picture, &island, false);
    out.extend(explore_kind(planner, picture, &island, true));
    out
}

/// The mood's settings for explore goals by air or by land.
pub(super) fn explore_settings(ego: &Ego, by_air: bool) -> &tgdata::sai::Explore {
    let exploration = &ego.goal_engine.exploration;
    match by_air {
        true => &exploration.air_recon_goals,
        false => &exploration.deep_goals,
    }
}

/// The explore goals carried out by air, each by a plane its side's recon
/// groups fly, or else by an organization.
fn explore_kind(
    planner: &mut Planner,
    picture: &Picture,
    island: &[usize],
    by_air: bool,
) -> Vec<Goal> {
    let ego = planner.held_ego();
    let kind = explore_settings(&ego, by_air);
    let explore_flares = || (planner.flares.heeded().iter()).filter(|f| f.asks == Asks::Explore);
    let flare = strongest(explore_flares());
    let flared: Vec<usize> = explore_flares().filter_map(|f| f.region).collect();
    let share = kind.percent_to_count_region_explored;
    let explored = explored_shares(picture, island);
    let unexplored: Arc<Vec<bool>> = Arc::new(
        explored
            .iter()
            .map(|e| e.is_some_and(|e| e <= share))
            .collect(),
    );
    let regions = explored.iter().flatten();
    let (counted, all) = (
        regions.clone().filter(|&&e| e >= share).count(),
        regions.count(),
    );
    let counted = counted as f32 / all.max(1) as f32;
    let hidden = hidden(picture, kind);
    let mut out = Vec::new();
    for n in 0..kind.num_goals {
        let key = match by_air {
            true => Key::AirRecon(n),
            false => Key::Explore(n),
        };
        let priority = slid(kind, n, counted) + flare;
        // Each candidate with the largest of its reasons' bonuses.
        let mut bonuses: BTreeMap<usize, f32> = BTreeMap::new();
        let mut offer = |region: usize, bonus: f32| {
            let b = bonuses.entry(region).or_insert(f32::MIN);
            *b = b.max(bonus);
        };
        if let Some(&r) = planner.fighting.exploring.get(&key) {
            offer(r, kind.current_region_bonus);
        }
        for &r in &flared {
            offer(r, kind.flare_region_bonus);
        }
        for _ in 0..kind.num_random_candidates {
            let r = *crate::pick(island, planner.chance()).expect("not empty");
            offer(r, kind.random_candidate_bonus);
        }
        for (&r, &count) in &hidden {
            if planner.chance() < kind.intuition_probability {
                let scale = match kind.intuition_region_exponent > 0.0 {
                    true => libm::powf(count as f32, kind.intuition_region_exponent),
                    false => 1.0,
                };
                offer(r, kind.intuition_region_bonus * scale);
            }
        }
        // Each one's fuzz is drawn now, and one more for the explorer's
        // own region, which isn't known yet.
        let candidates = (bonuses.into_iter())
            .map(|(r, bonus)| (r, (bonus, planner.fuzz(kind.fuzzy_factor))))
            .collect();
        let places = Places {
            candidates,
            spare_fuzz: planner.fuzz(kind.fuzzy_factor),
            unexplored: unexplored.clone(),
        };
        out.push(Goal {
            key,
            priority,
            cost: 0.0,
            work: Work::Explore { by_air, places },
        });
    }
    out
}

/// The regions an explore goal might go to, as its think found them
/// before its explorer was chosen.
#[derive(Debug, Clone)]
pub(super) struct Places {
    /// Each candidate region with its bonus and fuzz.
    candidates: BTreeMap<usize, (f32, f32)>,
    /// The fuzz of the explorer's own region, should that not already be
    /// a candidate.
    spare_fuzz: f32,
    /// Which regions of the main island its side hasn't explored.
    unexplored: Arc<Vec<bool>>,
}

/// Where explore goal `key` sends its explorer, which is at `explorer` (a
/// plane at its own place while it flies, else at its base): the candidate that scores
/// best above 0, or none, as always with no explorer
/// ([computer-players#explore-region-score], [computer-players#explore-no-region]).
///
/// [computer-players#explore-region-score]: ../../../../docs/spec/computer-players.toml
/// [computer-players#explore-no-region]: ../../../../docs/spec/computer-players.toml
pub(super) fn explore_region(
    planner: &Planner,
    picture: &Picture,
    key: &Key,
    by_air: bool,
    places: &Places,
    explorer: Option<[f32; 2]>,
) -> Option<usize> {
    let world = picture.world;
    let explorer = explorer?;
    let kind = explore_settings(planner.ego(), by_air);
    let island = world.regions.main_island();
    let mut candidates = places.candidates.clone();
    if let Some(r) = picture.region(explorer) {
        let c = candidates.entry(r).or_insert((f32::MIN, places.spare_fuzz));
        c.0 = c.0.max(kind.actor_region_bonus);
    }
    let [from_centre, from_last, from_explorer] = kind.distance_factors();
    let last = planner
        .fighting
        .exploring
        .get(key)
        .map(|&r| picture.centre(r));
    let actor = Some(explorer);
    let mut best: Option<(f32, usize)> = None;
    for (region, (bonus, fuzz)) in candidates {
        if bonus <= 0.0 || !island.contains(&region) {
            continue;
        }
        let at = picture.centre(region);
        let (fog, reached) = fog_score(world, kind, &places.unexplored, region);
        let distance = |factor: Option<tgdata::sai::DistanceFactor>, from: Option<[f32; 2]>| match (
            factor, from,
        ) {
            (Some(f), Some(from)) => distance_factor(&f, crate::distance(at, from)),
            _ => Some(1.0),
        };
        let factors = [
            distance(from_centre, picture.side_centre),
            distance(from_last, last),
            distance(from_explorer, actor),
        ];
        let Some(mut factor) = factors.into_iter().try_fold(1.0, |f, g| Some(f * g?)) else {
            continue;
        };
        if kind.use_time_since_last_scouted && !reached {
            factor *= scouted_factor(planner, world, kind, region);
        }
        let score = (bonus + fog) * factor + fuzz;
        if score > 0.0 && best.is_none_or(|(b, _)| score > b) {
            best = Some((score, region));
        }
    }
    best.map(|(_, r)| r)
}

/// What a distance multiplies a region's worth as a place to explore by:
/// between the factor's floor and ceiling, or `None` beyond its cap.
fn distance_factor(f: &tgdata::sai::DistanceFactor, distance: f32) -> Option<f32> {
    if f.cap > 0.0 && distance > f.cap {
        return None;
    }
    let mut base = distance.min(f.max) / f.max.max(f32::EPSILON);
    if f.prefer_close {
        base = 1.0 - base;
    }
    Some(f.floor + libm::powf(base, f.exp) * (f.ceil - f.floor))
}

/// An explore goal's priority before flares
/// (`docs/spec/computer-players.toml#explore-priority`):
/// goal `n`'s, less its repeat penalty, slid in a straight line towards the
/// minimum by `counted`, the share of the main island counted as explored,
/// when above it; the minimum is no floor.
fn slid(kind: &tgdata::sai::Explore, n: u32, counted: f32) -> f32 {
    let p = kind.base_priority - kind.repeat_penalty * n as f32;
    match p > kind.min_priority {
        true => p - (p - kind.min_priority) * counted,
        false => p,
    }
}

/// The share of each region of the main island its side has itself
/// explored, `None` for the rest
/// (`docs/spec/computer-players.toml#explore-regions-counted`).
pub(super) fn explored_shares(picture: &Picture, island: &[usize]) -> Vec<Option<f32>> {
    let world = picture.world;
    let regions = world.regions.regions.len();
    let own = [picture.player];
    let (mut explored, mut all) = (vec![0u32; regions], vec![0u32; regions]);
    let side = world.pathing.side as i32;
    for y in 0..side {
        for x in 0..side {
            let at = crate::Tile { x, y }.centre();
            let Some(region) = world.regions.at(at) else {
                continue;
            };
            all[region] += 1;
            if world.seen_with(&own, at) != Seen::Unexplored {
                explored[region] += 1;
            }
        }
    }
    (0..regions)
        .map(|r| (all[r] > 0 && island.contains(&r)).then(|| explored[r] as f32 / all[r] as f32))
        .collect()
}

/// How a region scores for the fog near it: from `black_fog_priority`,
/// itself unexplored, down towards `grey_fog_priority` the more regions
/// away the nearest unexplored one is, and that with none within
/// `fog_search_depth`; and whether it's itself unexplored.
fn fog_score(
    world: &World,
    kind: &tgdata::sai::Explore,
    unexplored: &[bool],
    region: usize,
) -> (f32, bool) {
    let (black, grey) = (kind.black_fog_priority, kind.grey_fog_priority);
    let Ok(depth) = u32::try_from(kind.fog_search_depth) else {
        return (grey, false);
    };
    let steps = world.regions.steps(region);
    let nearest = (0..unexplored.len())
        .filter(|&r| unexplored[r])
        .filter_map(|r| steps[r])
        .filter(|&s| s <= depth)
        .min();
    match nearest {
        Some(s) => (
            black + (grey - black) * s as f32 / (depth + 1) as f32,
            s == 0,
        ),
        None => (grey, false),
    }
}

/// What the time since its side last saw enough of a region multiplies
/// its worth as a place to explore by: nothing while it still does.
fn scouted_factor(
    planner: &Planner,
    world: &World,
    kind: &tgdata::sai::Explore,
    region: usize,
) -> f32 {
    let at = planner.operations.explored_at(region).unwrap_or(0.0);
    if at == world.time {
        return 1.0;
    }
    let since = world.time - at;
    let most = kind.time_since_last_scouted_max.max(f32::EPSILON);
    libm::powf(since.min(most) / most, kind.time_since_last_scouted_exp)
}

/// How many things its side has no picture of each region of the main
/// island holds, of those the goal's kind counts, within
/// `intuition_distance` regions of its buildings when that's 0 or more.
fn hidden(picture: &Picture, kind: &tgdata::sai::Explore) -> BTreeMap<usize, u32> {
    let world = picture.world;
    let island = world.regions.main_island();
    let near: Option<Vec<bool>> = u32::try_from(kind.intuition_distance).ok().map(|most| {
        let mut near = vec![false; world.regions.regions.len()];
        for &b in &picture.buildings {
            let Some(from) = world.regions.at(world.buildings[b].position) else {
                continue;
            };
            for (r, s) in world.regions.steps(from).into_iter().enumerate() {
                near[r] |= s.is_some_and(|s| s <= most);
            }
        }
        near
    });
    let mut counted_settlements = HashSet::new();
    let mut out = BTreeMap::new();
    for (b, building) in world.buildings.iter().enumerate() {
        if !building.standing() || world.sides.friendly(picture.player, building.owner) {
            continue;
        }
        // It remembers the enemy things it's seen; others it knows by the
        // ground they stand on.
        let pictured = match picture.enemy_of(building.owner) {
            true => picture.known.iter().any(|k| k.piece == Piece::Building(b)),
            false => world.seen(picture.player, building.position) != Seen::Unexplored,
        };
        if pictured {
            continue;
        }
        let counts = match world.settlement_of(b) {
            Some(s) => kind.intuition_count_settlements && counted_settlements.insert(s),
            None => kind.intuition_count_other_buildings,
        };
        let Some(region) = world.regions.at(building.position) else {
            continue;
        };
        let reachable = near.as_ref().is_none_or(|near| near[region]);
        if counts && reachable && island.contains(&region) {
            *out.entry(region).or_default() += 1;
        }
    }
    out
}

/// Where its side's centre is: the middle of the buildings it has held
/// for long enough, its settlements' among them if the mood says so
/// ([computer-players#side-centre]).
///
/// [computer-players#side-centre]: ../../../../docs/spec/computer-players.toml
pub(super) fn side_centre(planner: &Planner, picture: &Picture) -> Option<[f32; 2]> {
    let world = picture.world;
    let e = &planner.ego().goal_engine.exploration;
    let held = (picture.buildings.iter().copied()).filter(|&b| {
        let since = planner.keeping.held_since(Piece::Building(b));
        since.is_some_and(|t| world.time >= t + e.kingdom_center_min_time_owned)
            && (e.kingdom_center_count_settlement_bldgs || world.settlement_of(b).is_none())
    });
    let at: Vec<[f32; 2]> = held.map(|b| world.buildings[b].position).collect();
    let n = at.len() as f32;
    (n > 0.0).then(|| {
        let sum = at
            .iter()
            .fold([0.0, 0.0], |s, p| [s[0] + p[0], s[1] + p[1]]);
        [sum[0] / n, sum[1] / n]
    })
}

/// The reactions between plans: pulling back from losing fights,
/// setting units on enemies near the fights they were sent to, answering
/// bombardment and putting regiments in formation.
pub(super) fn react(planner: &mut Planner, world: &World, player: u32) -> Vec<Command> {
    let mut fighting: Vec<usize> = (planner.serving_organizations())
        .filter(|&r| ours(world, player, r))
        .collect();
    fighting.sort_unstable();
    let mut orders = retreats(planner, world, player, &fighting);
    orders.extend(returns(planner, world, player));
    orders.extend(made_up(planner, world, player));
    let called_back = recalls(planner, world, player);
    fighting.retain(|&r| (planner.serving_of(r)).is_none_or(|key| !called_back.contains(key)));
    orders.extend(pursuits(planner, world, player, &fighting));
    let shelled = shelled_in_place(planner, world, player, &orders);
    orders.extend(shelled);
    orders.extend(formations(planner, world, player));
    orders
}

/// How a region stands for a side, for the formation its regiments there
/// take.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Standing {
    Unthreatened,
    Threatened,
    Combat,
}

/// Orders putting each of its regiments in the formation its goal has
/// for how its region stands ([computer-players#formations]).
///
/// [computer-players#formations]: ../../../../docs/spec/computer-players.toml
fn formations(planner: &Planner, world: &World, player: u32) -> Vec<Command> {
    let reacting = &planner.ego().reactive_ai;
    let known = picture::known(world, player, &world.sees_units(player), planner.known());
    let mut standings: HashMap<usize, Standing> = HashMap::new();
    let mut orders = Vec::new();
    for r in (0..world.organizations.len()).filter(|&r| ours(world, player, r)) {
        let Some(region) = world.regions.at(world.centre(r)) else {
            continue;
        };
        let standing = *standings
            .entry(region)
            .or_insert_with(|| standing(planner, world, &known, region));
        let kind = planner.serving_of(r).map(Key::kind);
        let formations = reacting.formations(kind);
        let wanted = match standing {
            Standing::Combat => &formations.combat_formation,
            Standing::Threatened => &formations.threatened_formation,
            Standing::Unthreatened => &formations.unthreatened_formation,
        };
        let o = &world.organizations[r];
        let Some(formation) = wanted.as_ref().and_then(|id| {
            (o.formations.iter()).position(|f| !f.id.is_empty() && *id == f.id.as_str())
        }) else {
            continue;
        };
        let order = Command::Formation {
            organization: r,
            formation,
        };
        if formation != o.formation && world.check(player, &order).is_ok() {
            orders.push(order);
        }
    }
    orders
}

/// How `region` stands for its side ([computer-players#formation-threat]):
/// in combat with an enemy thing with strength it knows of there or next
/// door, else threatened or not by the enemies' share of its own
/// influence there.
///
/// [computer-players#formation-threat]: ../../../../docs/spec/computer-players.toml
fn standing(planner: &Planner, world: &World, known: &[Known], region: usize) -> Standing {
    let neighbours = &world.regions.regions[region].neighbours;
    let near = |g: usize| g == region || neighbours.iter().any(|&(n, _)| n == g);
    let fighting = known.iter().any(|k| {
        (world.regions.at(world.middle(k.piece))).is_some_and(near)
            && combat_value(world, k.piece) > 0.0
    });
    if fighting {
        return Standing::Combat;
    }
    let ratio = planner.ego().reactive_ai.threatened_region_influence_ratio;
    match planner.fighting.strength.get(region) {
        Some(&(own, enemy)) if own > 0.0 && enemy / own < ratio => Standing::Unthreatened,
        _ => Standing::Threatened,
    }
}

/// The region the fight a goal of `key` is about is in.
fn fight_region(world: &World, key: &Key) -> Option<usize> {
    match *key {
        Key::Attack(g) | Key::Defend(g) => Some(g),
        Key::AttackThing(piece) | Key::DefendThing(piece) => world.regions.at(world.middle(piece)),
        _ => None,
    }
}

/// Whether the organization at `r` ever has a recover goal: only what moves
/// on land, never a ship ([computer-players#who-recovers]). One unpacked
/// goes by the truck it packs into.
///
/// [computer-players#who-recovers]: ../../../../docs/spec/computer-players.toml
pub(super) fn recovers(world: &World, r: usize) -> bool {
    let members = &world.organizations[r].units;
    let units = || {
        (members.iter().map(|&u| &world.units[u]))
            .filter(|u| u.alive() || matches!(u.left, Some(crate::Left::Unpacked(_))))
    };
    units().any(|u| u.speed_max > 0.0) && units().all(|u| u.domain == tgmap::Domain::Land)
}

/// Whether the organization at `r` is an enemy of `player`'s on the map.
fn enemy(world: &World, player: u32, r: usize) -> bool {
    counted(world, r)
        && world.sides.relation(player, world.organizations[r].owner) == tgmap::Relation::Enemy
}

/// Orders pulling those of `fighting` back from fights they're losing
/// and able to recover from, each over to its recover goal
/// ([computer-players#retreat]).
///
/// [computer-players#retreat]: ../../../../docs/spec/computer-players.toml
fn retreats(planner: &mut Planner, world: &World, player: u32, fighting: &[usize]) -> Vec<Command> {
    let reacting = planner.ego().reactive_ai.clone();
    let mut orders = Vec::new();
    for &r in fighting {
        if world.organizations[r].engaged.is_empty() || planner.fighting.retreating(r) {
            continue;
        }
        if health_share(world, r) >= reacting.unit_retreat_max_health
            || !can_recover(planner, world, player, r)
        {
            continue;
        }
        let (ours, theirs) = fight_around(world, player, r, reacting.unit_retreat_depth);
        if theirs > 0.0
            && ours / theirs < reacting.unit_retreat_cv_ratio
            && planner.chance() < reacting.unit_retreat_probability
        {
            orders.extend(go_over(planner, world, player, r));
        }
    }
    orders
}

/// Moves the organization at `r` over to its recover goal, carried out from
/// now on, marked as retreating: its recover order.
fn go_over(planner: &mut Planner, world: &World, player: u32, r: usize) -> Option<Command> {
    let order = recover_order(planner, world, player, r, false, None);
    planner.keep_carried(Key::Recover(r));
    planner.serve(Member::Organization(r), Key::Recover(r));
    planner.fighting.mark(world, r);
    order.filter(|c| world.check(player, c).is_ok())
}

/// Orders sending each of its bombarded organizations that can't move
/// over to its recover goal, whatever goal it serves and whatever its
/// health and morale ([computer-players#bombarded-cant-move]). `given` are
/// the orders this think has given so far: one waiting for it means it
/// isn't standing still.
///
/// [computer-players#bombarded-cant-move]: ../../../../docs/spec/computer-players.toml
fn shelled_in_place(
    planner: &mut Planner,
    world: &World,
    player: u32,
    given: &[Command],
) -> Vec<Command> {
    let mut orders = Vec::new();
    for r in 0..world.organizations.len() {
        let o = &world.organizations[r];
        let shelled = (o.bombarded.iter()).any(|b| b.remembered(world.time) && !world.left(b.by));
        // Unpacked, it has no members on the map to count it by.
        let hq = world.unpacked_hq(r);
        let orderable = match hq {
            Some(b) => {
                let held = o.owner == player && world.buildings[b].owner == player;
                held && world.computer_may_order(r) && world.computer_may_use(b)
            }
            None => world.unpacking(r) && ours(world, player, r),
        };
        if !shelled || !orderable || !recovers(world, r) {
            continue;
        }
        let moving = (world.survivors(r)).any(|u| world.units[u].moving());
        let ordered = (given.iter().chain(&orders)).any(|c| c.organization() == Some(r));
        if moving || !o.engaged.is_empty() || ordered {
            continue;
        }
        let recovering = planner.serving_of(r) == Some(&Key::Recover(r));
        if recovering || planner.fighting.retreating(r) {
            continue;
        }
        // Its building is what served its goal while it stood.
        if let Some(b) = hq {
            planner.release(Member::Building(b));
        }
        orders.extend(go_over(planner, world, player, r));
    }
    orders
}

/// Looks again at each of its units on its recover goal, or marked as
/// retreating on another, by the supply provider its place was chosen
/// round, giving its recover orders again, or sending it back to the fight
/// once its provider has packed up
/// ([computer-players#return-to-fight]).
///
/// [computer-players#return-to-fight]: ../../../../docs/spec/computer-players.toml
fn returns(planner: &mut Planner, world: &World, player: u32) -> Vec<Command> {
    let most_health = planner.ego().reactive_ai.unit_retreat_max_health;
    let mut recovering: Vec<usize> = (planner.serving_organizations())
        .filter(|&r| {
            planner.serving_of(r) == Some(&Key::Recover(r)) || planner.fighting.retreating(r)
        })
        .filter(|&r| ours(world, player, r) && !world.organizations[r].routing())
        .collect();
    recovering.sort_unstable();
    let mut orders = Vec::new();
    for r in recovering {
        let provider = planner.fighting.recovering_at.get(&r).map(|&(_, b)| b);
        let afresh = match provider.map(|b| &world.buildings[b]) {
            None => true,
            Some(b) if !b.standing() => true,
            Some(b) if b.supply.zone.is_none() => {
                let healed = !critical(planner, world, r) && health_share(world, r) > most_health;
                if healed || !can_recover(planner, world, player, r) {
                    rejoin(planner, world, r);
                    continue;
                }
                false
            }
            Some(_) => continue,
        };
        let order = recover_order(planner, world, player, r, afresh, None);
        orders.extend(order.filter(|c| world.check(player, c).is_ok()));
    }
    orders
}

/// Sends the organization at `r` back to the fight: onto its side's
/// defend goal for the region it stands in, carried out from now on, with
/// no order of its own ([computer-players#rejoin-defend-goal]).
///
/// [computer-players#rejoin-defend-goal]: ../../../../docs/spec/computer-players.toml
fn rejoin(planner: &mut Planner, world: &World, r: usize) {
    planner.fighting.recovering_at.remove(&r);
    let Some(region) = world.regions.at(world.centre(r)) else {
        return;
    };
    let key = Key::Defend(region);
    // Even one on that goal already is put on it anew.
    planner.fighting.forget(r);
    planner.keep_carried(key.clone());
    planner.serve(Member::Organization(r), key);
}

/// Ends the retreat mark of each marked organization made up to strength
/// on a goal other than its recover goal, which then gives it its orders
/// but for an attack, construct or unpack goal
/// ([computer-players#retreat-mark]).
///
/// [computer-players#retreat-mark]: ../../../../docs/spec/computer-players.toml
fn made_up(planner: &mut Planner, world: &World, player: u32) -> Vec<Command> {
    let mut marked: Vec<(usize, Vec<u32>)> = (planner.fighting.told.iter())
        .filter_map(|(&r, told)| match told {
            Told::Recover(had) => Some((r, had.clone())),
            _ => None,
        })
        .collect();
    marked.sort_unstable();
    let mut orders = Vec::new();
    for (r, had) in marked {
        planner.fighting.mark(world, r);
        let joined = members(world, r).iter().any(|u| !had.contains(u));
        let Some(key) = planner.serving_of(r).cloned() else {
            continue;
        };
        if !joined || health_share(world, r) < 1.0 || key == Key::Recover(r) {
            continue;
        }
        planner.fighting.forget(r);
        if key.unmarks() {
            planner.fighting.looking.insert(key);
            continue;
        }
        let to = match &key {
            Key::Explore(..) => explore_to(planner, world, &key, r),
            _ => None,
        };
        let Some(work) = planner.carried_work(&key) else {
            continue;
        };
        let given = choosing::unit_orders(planner, world, &key, work, r, to);
        if let Key::Defend(_) = key {
            planner.fighting.told.insert(r, Told::Orders);
        }
        orders.extend(given.into_iter().filter(|c| world.check(player, c).is_ok()));
    }
    orders
}

/// Has the goals looking between plans call units back to recover, their
/// orders held for the next plan: which of those goals call back all they
/// have ([computer-players#recover-while-reacting],
/// [computer-players#recover-orders-held]).
///
/// [computer-players#recover-while-reacting]: ../../../../docs/spec/computer-players.toml
/// [computer-players#recover-orders-held]: ../../../../docs/spec/computer-players.toml
fn recalls(planner: &mut Planner, world: &World, player: u32) -> HashSet<Key> {
    let mut whole = HashSet::new();
    if planner.fighting.looking.is_empty() {
        return whole;
    }
    let Some(picture) = planner.picture_between(world, player) else {
        return whole;
    };
    for recall in choosing::recalls(planner, &picture, &planner.fighting.looking) {
        for r in recall.units {
            if planner.fighting.had(r).is_none() {
                planner.fighting.mark(world, r);
            }
            let order = recover_order(planner, world, player, r, false, recall.from);
            planner.fighting.held.extend(order);
        }
        if recall.whole {
            whole.insert(recall.key);
        }
    }
    whole
}

/// The organization at `r` marked as retreating with the members it has.
pub(super) fn recovering(world: &World, r: usize) -> Told {
    Told::Recover(members(world, r))
}

/// The ids of the organization at `r`'s members.
fn members(world: &World, r: usize) -> Vec<u32> {
    world.survivors(r).map(|u| world.units[u].id).collect()
}

/// Where explore goal `key` sends the organization at `r` between
/// planning thinks: the region it picked at the last, else the one `r`
/// stands in, which becomes its region until the next; with neither, it
/// stops ([computer-players#explore-no-region]).
///
/// [computer-players#explore-no-region]: ../../../../docs/spec/computer-players.toml
fn explore_to(planner: &mut Planner, world: &World, key: &Key, r: usize) -> Option<[f32; 2]> {
    let region = (planner.fighting.exploring.get(key).copied())
        .or_else(|| world.regions.at(world.centre(r)))?;
    planner.fighting.exploring.insert(key.clone(), region);
    Some(world.regions.regions[region].centre)
}

/// The combat values of `player`'s side and its enemies in the fight
/// round the organization at `r`: it and those fighting it, out to `depth`
/// steps of who fights whom.
fn fight_around(world: &World, player: u32, r: usize, depth: u32) -> (f32, f32) {
    let mut web = vec![Piece::Organization(r)];
    let mut next = 0;
    for _ in 0..depth {
        let reached = web.len();
        for i in next..reached {
            for p in fighting_with(world, web[i]) {
                if !web.contains(&p) {
                    web.push(p);
                }
            }
        }
        next = reached;
    }
    let (mut ours, mut theirs) = (0.0, 0.0);
    for p in web {
        let owner = world.piece_owner(p);
        if world.sides.friendly(player, owner) {
            ours += combat_value(world, p);
        } else if world.sides.relation(player, owner) == Relation::Enemy {
            theirs += combat_value(world, p);
        }
    }
    (ours, theirs)
}

/// What's fighting `piece`, or it's fighting: the organizations engaged
/// with it either way, and the buildings firing on it or it fires on.
fn fighting_with(world: &World, piece: Piece) -> Vec<Piece> {
    let mut out = Vec::new();
    match piece {
        Piece::Organization(r) => out.extend(world.organizations[r].engaged.iter().copied()),
        Piece::Building(b) => out.extend(world.buildings[b].target.map(|t| world.piece(t))),
    }
    for (e, o) in world.organizations.iter().enumerate() {
        if o.engaged.contains(&piece) && counted(world, e) {
            out.push(Piece::Organization(e));
        }
    }
    for (b, building) in world.buildings.iter().enumerate() {
        let on = building.target.is_some_and(|t| world.piece(t) == piece);
        if on && building.standing() {
            out.push(Piece::Building(b));
        }
    }
    out
}

/// Orders setting those of `fighting` on enemy things near the fights
/// they were sent to, seen or not.
fn pursuits(planner: &mut Planner, world: &World, player: u32, fighting: &[usize]) -> Vec<Command> {
    let ego = planner.held_ego();
    let reacting = &ego.reactive_ai;
    let mut by_goal: BTreeMap<Key, Vec<usize>> = BTreeMap::new();
    for &r in fighting {
        if planner.fighting.retreating(r) {
            continue;
        }
        if let Some(key) = planner.serving_of(r) {
            by_goal.entry(key.clone()).or_default().push(r);
        }
    }
    let mut orders = Vec::new();
    for (key, units) in by_goal {
        let Some(region) = fight_region(world, &key) else {
            continue;
        };
        let steps = world.regions.steps(region);
        let near = |at: [f32; 2]| {
            (world.regions.at(at))
                .and_then(|g| steps[g])
                .is_some_and(|s| s <= reacting.attack_distance)
        };
        // A thing it was sent to attack is what those near it take on.
        if let Key::AttackThing(piece) = key {
            if world.left(piece)
                || world.sides.relation(player, world.piece_owner(piece)) != Relation::Enemy
            {
                continue;
            }
            for &r in units.iter().filter(|&&r| near(world.centre(r))) {
                orders.extend(pursue(world, player, r, piece));
                planner.fighting.told.insert(r, Told::Target);
            }
            continue;
        }
        let targets = targets(world, player, &units, &near, reacting);
        let centre = world.regions.regions[region].centre;
        let chosen = share_out(world, &units, &targets, reacting);
        for &r in &units {
            match chosen.get(&r) {
                Some(&piece) => {
                    orders.extend(pursue(world, player, r, piece));
                    planner.fighting.told.insert(r, Told::Target);
                    continue;
                }
                // The rest go back to the region from targets of before,
                // though not from the target their goal sent them onto.
                None if matches!(world.organizations[r].order, Order::Pursue(_))
                    && !world.organizations[r].task.onto_enemy =>
                {
                    let to = Command::Attack {
                        organization: r,
                        to: centre,
                    };
                    orders.extend(Some(to).filter(|c| world.check(player, c).is_ok()));
                }
                None => {}
            }
            // One left over free, or whose target is gone, is ordered to
            // the region it defends from now on
            // ([computer-players#recover-orders-counted]).
            //
            // [computer-players#recover-orders-counted]: ../../../../docs/spec/computer-players.toml
            let o = &world.organizations[r];
            let gone = planner.fighting.had(r) == Some(&Told::Target)
                && !matches!(o.order, Order::Pursue(piece) if !world.left(piece));
            if matches!(key, Key::Defend(_)) && (o.engaged.is_empty() || gone) {
                planner.fighting.told.insert(r, Told::Orders);
            }
        }
    }
    orders
}

/// The order setting the organization at `r` on `enemy`, unless it's on
/// it already or the match wouldn't take it.
fn pursue(world: &World, player: u32, r: usize, enemy: Piece) -> Option<Command> {
    let o = &world.organizations[r];
    if o.order == Order::Pursue(enemy) || o.engaged.contains(&enemy) {
        return None;
    }
    let pursue = Command::Pursue {
        organization: r,
        enemy,
        unit: None,
    };
    world.check(player, &pursue).is_ok().then_some(pursue)
}

/// The enemy things a goal's `units` may be set on, with their combat
/// values, nearest the units first: every one `near` the fight that can be
/// taken, seen or not, or only those already fighting when the units are
/// too weak for them all.
fn targets(
    world: &World,
    player: u32,
    units: &[usize],
    near: &dyn Fn([f32; 2]) -> bool,
    reacting: &tgdata::sai::Reacting,
) -> Vec<(Piece, f32)> {
    let mut out: Vec<(Piece, f32, bool)> = Vec::new();
    for e in 0..world.organizations.len() {
        if enemy(world, player, e) && near(world.centre(e)) {
            let fighting = !world.organizations[e].engaged.is_empty();
            out.push((
                Piece::Organization(e),
                combat_value(world, Piece::Organization(e)),
                fighting,
            ));
        }
    }
    for (b, building) in world.buildings.iter().enumerate() {
        let theirs = world.sides.relation(player, building.owner) == Relation::Enemy;
        if !theirs || !building.standing() || !world.can_be_taken(crate::Target::Building(b)) {
            continue;
        }
        if near(building.position) {
            let fighting = building.target.is_some();
            out.push((
                Piece::Building(b),
                combat_value(world, Piece::Building(b)),
                fighting,
            ));
        }
    }
    let ours: f32 = (units.iter())
        .map(|&r| combat_value(world, Piece::Organization(r)))
        .sum();
    let theirs: f32 = out.iter().map(|t| t.1).sum();
    if ours < reacting.min_attack_advantage * theirs {
        out.retain(|t| t.2);
    }
    let from = world.average(
        &units
            .iter()
            .flat_map(|&r| world.survivors(r))
            .collect::<Vec<_>>(),
    );
    let distance = |p: Piece| crate::distance(world.middle(p), from);
    out.sort_by(|a, b| distance(a.0).total_cmp(&distance(b.0)));
    out.into_iter().map(|(p, v, _)| (p, v)).collect()
}

/// Which of `units` goes after which of `targets`: each target gets the
/// nearest free units until it faces `min_attack_advantage` times its
/// combat value, then each again up to `max_attack_advantage`, units
/// already fighting only once no free ones are left.
fn share_out(
    world: &World,
    units: &[usize],
    targets: &[(Piece, f32)],
    reacting: &tgdata::sai::Reacting,
) -> HashMap<usize, Piece> {
    let mut chosen: HashMap<usize, Piece> = HashMap::new();
    let mut facing = vec![0.0f32; targets.len()];
    for advantage in [reacting.min_attack_advantage, reacting.max_attack_advantage] {
        for (t, &(piece, value)) in targets.iter().enumerate() {
            let at = world.middle(piece);
            while facing[t] < advantage * value {
                let next = (units.iter().copied())
                    .filter(|r| !chosen.contains_key(r))
                    .min_by(|&a, &b| {
                        let busy = |r: usize| !world.organizations[r].engaged.is_empty();
                        let far = |r: usize| crate::distance(world.centre(r), at);
                        (busy(a), far(a))
                            .partial_cmp(&(busy(b), far(b)))
                            .unwrap_or(std::cmp::Ordering::Equal)
                    });
                let Some(r) = next else {
                    return chosen;
                };
                chosen.insert(r, piece);
                facing[t] += combat_value(world, Piece::Organization(r));
            }
        }
    }
    chosen
}

#[cfg(test)]
mod tests {
    use tgdata::sai::{DefendPriority, DistanceFactor};

    use super::{Threat, distance_factor, most_worth_defending, recover_spot, slid, threat};
    use crate::Piece;
    use crate::computer::picture::Picture;

    #[test]
    fn explore_priority_slides_to_its_minimum_as_the_island_is_explored() {
        let kind = tgdata::sai::Explore {
            base_priority: 200.0,
            repeat_penalty: 150.0,
            min_priority: 100.0,
            ..Default::default()
        };
        assert_eq!(slid(&kind, 0, 0.0), 200.0);
        assert_eq!(slid(&kind, 0, 0.5), 150.0);
        assert_eq!(slid(&kind, 0, 1.0), 100.0);
        // A later goal the penalty puts below the minimum stays there.
        assert_eq!(slid(&kind, 1, 0.5), 50.0);
        // AA's, where base and minimum are equal, never tails off.
        let aa = tgdata::sai::Explore {
            base_priority: 500.0,
            min_priority: 500.0,
            ..Default::default()
        };
        assert_eq!(slid(&aa, 0, 1.0), 500.0);
    }

    #[test]
    fn distance_scales_a_region_between_floor_and_ceiling() {
        let far = DistanceFactor {
            cap: -1.0,
            max: 400.0,
            exp: 1.0,
            ceil: 1.0,
            floor: 0.7,
            prefer_close: false,
        };
        assert_eq!(distance_factor(&far, 0.0), Some(0.7));
        assert_eq!(distance_factor(&far, 200.0), Some(0.85));
        assert_eq!(distance_factor(&far, 800.0), Some(1.0));
        let close = DistanceFactor {
            prefer_close: true,
            cap: 100.0,
            ..far
        };
        assert_eq!(distance_factor(&close, 0.0), Some(1.0));
        assert_eq!(distance_factor(&close, 101.0), None);
        let uncapped = DistanceFactor { cap: 0.0, ..close };
        assert_eq!(distance_factor(&uncapped, 500.0), Some(0.7));
    }

    /// Player 1's headquarters, with the whole map one region.
    fn one_region() -> crate::World {
        let mut w = crate::testing::headquarters();
        let side = w.pathing.size();
        let whole = tgmap::Region {
            centre: [side / 2.0, side / 2.0],
            neighbours: Vec::new(),
            island: None,
        };
        w.regions = std::sync::Arc::new(tgmap::Regions::laid_out(&w.pathing, vec![whole]));
        w
    }

    #[test]
    fn any_enemy_strength_in_a_region_puts_it_at_risk_of_capture() {
        let w = one_region();
        let mut picture = Picture::new(&w, 1, &mut Vec::new());
        for strength in [
            &mut picture.friendly,
            &mut picture.friendly_static,
            &mut picture.friendly_border,
            &mut picture.enemy,
            &mut picture.enemy_static,
            &mut picture.enemy_border,
        ] {
            strength.fill(0.0);
        }
        let d = DefendPriority::default();
        let at = |picture: &Picture, d: &DefendPriority| {
            let t = threat(picture, d, 0);
            (t.added, t.factor)
        };
        assert_eq!(at(&picture, &d), (0.0, 1.0));
        picture.enemy[0] = 2.0;
        assert_eq!(at(&picture, &d), (1.0, 2.0));
        picture.friendly[0] = 1000.0;
        assert_eq!(at(&picture, &d), (1.0, 2.0));
        // Its own side's border takes 3^2 × 0.5 off where the mood says so.
        picture.friendly_border[0] = 3.0;
        let d = DefendPriority {
            friendly_border_influence_exponent: 2.0,
            friendly_border_influence_multiplier: -0.5,
            ..d
        };
        assert_eq!(at(&picture, &d), (-3.5, 2.0));
    }

    #[test]
    fn each_ally_weighs_the_threat_again() {
        let (own, theirs) = (Piece::Building(0), Piece::Building(1));
        let threat = Threat {
            added: 10.0,
            factor: 2.0,
        };
        let most = |sides: &[(Option<(Piece, f32)>, f32)]| {
            most_worth_defending(sides.iter().copied(), &threat)
        };
        let mine = (Some((own, 20.0)), 1.0);
        assert_eq!(most(&[mine]), (60.0, Some(own)));
        // An ally after it cuts it, with nothing there or something worth
        // less than what it came to; one before it with nothing doesn't.
        assert_eq!(most(&[mine, (None, 0.5)]), (70.0, Some(own)));
        assert_eq!(
            most(&[mine, (Some((theirs, 50.0)), 0.5)]),
            (70.0, Some(own))
        );
        assert_eq!(most(&[(None, 0.5), mine]), (60.0, Some(own)));
        // One worth more than it came to is defended instead.
        assert_eq!(
            most(&[mine, (Some((theirs, 90.0)), 0.5)]),
            (100.0, Some(theirs))
        );
        // Below 0 it's weighed no more.
        let relief = Threat {
            added: -30.0,
            factor: 2.0,
        };
        let sides = [mine, (None, 0.5)];
        assert_eq!(most_worth_defending(sides.into_iter(), &relief).0, -20.0);
    }

    #[test]
    fn a_region_remembers_the_last_side_to_have_had_something_fixed_there() {
        let mut w = one_region();
        let mut memory = super::Memory::default();
        assert_eq!(memory.fixed_sides(0), 0);
        memory.note_fixed(&w);
        assert_eq!(memory.fixed_sides(0), 1);
        w.add_buildings(&[crate::testing::building(90, 3, [40.0, 40.0])]);
        memory.note_fixed(&w);
        assert_eq!(memory.fixed_sides(0), 3);
        w.buildings[1].owner = 1;
        memory.note_fixed(&w);
        assert_eq!(memory.fixed_sides(0), 3);
    }

    #[test]
    fn only_what_cannot_move_is_defended() {
        let mut w = one_region();
        for owner in [1, 3] {
            let mut truck = crate::testing::truck();
            truck.owner = owner;
            w.add_organization(&truck);
        }
        let picture = Picture::new(&w, 1, &mut Vec::new());
        assert_eq!(
            super::defended(&picture).collect::<Vec<_>>(),
            [Piece::Building(0)]
        );
    }

    #[test]
    fn a_point_to_recover_at_moves_to_where_the_leader_fits() {
        let mut w = crate::testing::division();
        let leader = w.leading(1);
        w.units[leader].facing = [0.0, 1.0];
        let at = [40.0, 40.0];
        assert_eq!(recover_spot(&w, 1, at), Some(at));
        // A house over it and the first ring: the first spot of the
        // second ring, the way the leader faces.
        w.add_buildings(&[crate::testing::building(90, 1, at)]);
        assert_eq!(recover_spot(&w, 1, at), Some([40.0, 44.0]));
        // One too big to get out of within the rings: nowhere.
        let mut big = crate::testing::building(91, 1, at);
        let o = big.obstacle.as_mut().unwrap();
        let wide = tgdata::Shape::Rect {
            width: 12.0,
            height: 12.0,
        };
        (o.shape, o.soft) = (wide, wide);
        w.add_buildings(&[big]);
        assert_eq!(recover_spot(&w, 1, at), None);
    }
}
