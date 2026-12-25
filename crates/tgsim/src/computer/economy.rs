//! The goals that build a side up: recruiting, research, unpacking its
//! trucks, attaching companies to headquarters and putting up buildings.

use std::collections::HashMap;

use tgdata::Id;
use tgdata::sai::{Ego, RecruitRequest};
use tgmap::Obstacle;

use super::delivering::{self, Carried};
use super::flares::{Asks, strongest};
use super::liking;
use super::picture::{Picture, combat_value};
use super::planner::{Goal, Key, Planner, Work};
use crate::economy::Change;
use crate::{Command, Piece, Refused, Researchable};

/// The combat value one request for fighting strength asks for.
const MILITARY_REQUEST: f32 = 10.0;

/// Where its economy goals last settled on, kept from think to think.
#[derive(Debug, Default)]
pub(super) struct Memory {
    /// The region each truck was last sent to unpack in.
    unpacking: HashMap<usize, usize>,
    /// The building each region's construct goal settled on, and where.
    sites: HashMap<usize, (Id, [f32; 2])>,
}

pub(super) fn goals(planner: &mut Planner, picture: &Picture) -> Vec<Goal> {
    // Its construct goals ask for builders as it recruits.
    let (construct, wanted) = construct(planner, picture);
    let mut out = recruit(planner, picture, &wanted);
    out.extend(research(planner, picture));
    out.extend(unpack(planner, picture));
    out.extend(attach(planner, picture));
    out.extend(construct);
    out
}

/// Something one of its buildings could recruit now.
struct Offer<'w> {
    building: usize,
    template: &'w Id,
    organization: &'w tgmap::Organization,
    cost: f32,
    combat_value: f32,
    carried: Carried,
    /// The order that recruits it, or for one dropped from the air,
    /// that would recruit it with nowhere to drop it.
    command: Command,
}

impl Offer<'_> {
    /// Its templates, whose properties are its own: the organization's and
    /// its members', but not what it unpacks into.
    fn templates(&self) -> Vec<&Id> {
        let o = self.organization;
        let mut out = vec![&o.template];
        for m in &o.members {
            if !o.lone() {
                out.push(&m.template);
            }
        }
        out
    }

    /// What it's worth to the side with `parts` weighed: weighed nowhere,
    /// its organization's own template and each of its members, a single
    /// unit as just the one.
    fn worth(&self, ego: &Ego, picture: &Picture, parts: liking::Parts) -> f32 {
        let o = self.organization;
        let world = picture.world;
        let unpacks = o.unpacks.as_ref().map(|u| &u.building.template);
        let one = |template, unpacks, mobile| liking::One {
            template,
            unpacks,
            at: None,
            mobile,
            strength: world.template_value(template),
            standing: false,
            own: Vec::new(),
        };
        let mut things = Vec::new();
        if !o.lone() {
            things.push(one(&o.template, unpacks, true));
        }
        for m in &o.members {
            things.push(one(
                &m.template,
                unpacks.filter(|_| o.lone()),
                m.speed > 0.0,
            ));
        }
        liking::worth(ego, picture, picture.player, parts, &things)
    }

    /// Whether it's a builder or a truck, rather than for fighting.
    fn works(&self) -> bool {
        self.organization.unpacks.is_some()
            || (self.organization.members.iter())
                .any(|m| m.fighter.as_ref().is_some_and(|f| !f.builds.is_empty()))
    }
}

/// What its recruiting buildings that could queue something now offer.
fn offers<'w>(ego: &Ego, picture: &Picture<'w>) -> Vec<Offer<'w>> {
    let world = picture.world;
    let mut out = Vec::new();
    for b in queueing(ego, picture) {
        let Some(list) = world.rules.recruit_lists.get(&world.buildings[b].template) else {
            continue;
        };
        for template in list {
            // A settlement recruits at once; other buildings commission,
            // some to have it carried somewhere.
            let (command, carried) = match world.settlement_of(b) {
                Some(settlement) => {
                    let recruit = Command::Recruit {
                        settlement,
                        template: template.clone(),
                        hero: None,
                    };
                    (recruit, Carried::Out)
                }
                None => {
                    let commission = Command::Commission {
                        building: b,
                        template: template.clone(),
                    };
                    (commission, Carried::of(&world.rules, template))
                }
            };
            match world.check(picture.player, &command) {
                Ok(()) | Err(Refused::Unaffordable) => {}
                Err(_) => continue,
            }
            let Some(organization) = world.rules.raisable.get(template) else {
                continue;
            };
            // Whether it fits the side's limits is weighed once its goals
            // are made.
            let combat_value = (organization.members.iter())
                .map(|m| world.template_value(&m.template))
                .sum();
            out.push(Offer {
                building: b,
                template,
                organization,
                cost: world.cost(b, organization),
                combat_value,
                carried,
                command,
            });
        }
    }
    out
}

/// Its buildings that could queue something now, as a person would see
/// them: not busy, and with room in their queues for another item.
fn queueing<'a>(ego: &Ego, picture: &'a Picture) -> impl Iterator<Item = usize> + 'a {
    let world = picture.world;
    let most = ego.goal_engine.build_queue_max_items.max(1) as usize;
    (picture.buildings.iter().copied()).filter(move |&b| {
        let building = &world.buildings[b];
        !building.busy() && building.queue.len() < most
    })
}

/// What it's asking a recruit for.
enum Asked<'a> {
    /// What a request of the mood asks, for the thing it was made for.
    Specific(&'a Id),
    Military,
    /// A builder for a building a construct goal wants.
    Builder(&'a Id),
}

impl Asked<'_> {
    /// Whether `offer` answers it.
    fn answered_by(&self, offer: &Offer) -> bool {
        match *self {
            Asked::Specific(thing) => offer.templates().contains(&thing),
            Asked::Military => offer.combat_value > 0.0,
            Asked::Builder(building) => {
                offer.organization.unpacks.is_some()
                    || (offer.organization.members.iter()).any(|m| {
                        m.fighter
                            .as_ref()
                            .is_some_and(|f| f.builds.contains(building))
                    })
            }
        }
    }
}

/// Each think's recruit goals, made afresh from the mood's requests and
/// what its construct goals want built.
fn recruit(planner: &mut Planner, picture: &Picture, wanted: &[Id]) -> Vec<Goal> {
    let ego = planner.held_ego();
    let world = picture.world;
    let recruiting = &ego.goal_engine.recruiting;
    let offers = offers(&ego, picture);
    let listed: Vec<String> = (offers.iter())
        .map(|o| format!("{} {:.0}", o.template, o.combat_value))
        .collect();
    log::debug!("{}: recruits from {listed:?}", picture.player);
    if offers.is_empty() {
        return Vec::new();
    }
    let mut requests: Vec<(f32, Asked)> = Vec::new();
    for request in &recruiting.specific_recruit_request {
        // Each thing it answers, once whatever recruits it.
        let mut things: Vec<&Offer> = Vec::new();
        for offer in offers.iter().filter(|o| answers(picture, request, o)) {
            if !things.iter().any(|t| t.template == offer.template) {
                things.push(offer);
            }
        }
        for thing in things {
            let priority = request_priority(&ego, picture, request, thing);
            if priority <= 0.0 && !thing.organization.lone() {
                continue;
            }
            for _ in 0..request.number_to_request {
                requests.push((priority, Asked::Specific(thing.template)));
            }
        }
    }
    for _ in 0..recruiting.num_military_goals {
        requests.push((0.0, Asked::Military));
    }
    requests.extend(wanted.iter().map(|b| (0.0, Asked::Builder(b))));
    requests.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut picked: HashMap<&Id, u32> = HashMap::new();
    let mut military_done = false;
    let mut made: Vec<Made> = Vec::new();
    for (priority, asked) in requests {
        let military = matches!(asked, Asked::Military);
        if military && military_done {
            continue;
        }
        let mut strength = 0.0;
        loop {
            let mut best: Option<(f32, &Offer)> = None;
            for offer in &offers {
                let templates = offer.templates();
                let most = liking::most_per_think(&ego, world, &templates);
                let fits = asked.answered_by(offer);
                if !fits || picked.get(offer.template).copied().unwrap_or(0) >= most {
                    continue;
                }
                let score = candidate(planner, &ego, picture, offer, &asked);
                if score > 0.0 && best.is_none_or(|(b, _)| score > b) {
                    best = Some((score, offer));
                }
            }
            let Some((_, offer)) = best else {
                break;
            };
            let nth = picked.entry(offer.template).or_default();
            *nth += 1;
            let key = Key::Recruit(offer.template.clone(), *nth);
            // Among those that recruit it now, any will do.
            let at: Vec<&Offer> = (offers.iter())
                .filter(|o| o.template == offer.template)
                .collect();
            let chosen = *crate::pick(&at, planner.chance()).expect("it has an offer");
            // One with nowhere to be dropped isn't recruited this think.
            let Some((command, risk)) = delivered(planner, picture, chosen) else {
                break;
            };
            // Its worth is weighed again, with a new random amount.
            let worth = candidate(planner, &ego, picture, offer, &asked);
            made.push(Made {
                goal: Goal {
                    key,
                    priority: (priority + worth) * risk,
                    cost: chosen.cost,
                    work: Work::Order(command),
                },
                offer: chosen,
                military,
            });
            strength += offer.combat_value;
            if !military || strength >= MILITARY_REQUEST {
                break;
            }
        }
        if military && strength > 0.0 {
            military_done = true;
        }
    }
    made.sort_by(|a, b| b.goal.priority.total_cmp(&a.goal.priority));
    made.truncate(recruiting.max_goals_per_think as usize);
    within_limits(&ego, picture, made)
}

/// The priority of `request` for the thing `thing` recruits.
fn request_priority(ego: &Ego, picture: &Picture, request: &RecruitRequest, thing: &Offer) -> f32 {
    let property = request.property_ids.as_ref().filter(|p| !is_null(p));
    let named: Vec<&Id> = request.recruit_ids.iter().collect();
    let n = liking::owned(picture, &named, property);
    let mut priority = request.base_priority
        + thing.worth(ego, picture, liking::Parts::MILITARY) * request.economic_value_multiplier
        - request.repeat_penalty * n as f32;
    if n == 0 {
        priority += request.one_time_bonus;
    }
    if is_hq(picture, thing) && !hq_with_room(picture, thing) {
        priority += request.hq_type_not_available_bonus;
    }
    priority
}

/// A recruit goal made, with what it recruits.
struct Made<'o> {
    goal: Goal,
    offer: &'o Offer<'o>,
    /// Whether it was made for fighting strength.
    military: bool,
}

/// The goals of `made`, best first, that fit the side's limits along with
/// those kept before them, or that make room by disbanding something.
fn within_limits(ego: &Ego, picture: &Picture, made: Vec<Made>) -> Vec<Goal> {
    let world = picture.world;
    let fits = |changes: &[Change]| {
        let (_, after) = world.preview_all(picture.player, changes);
        after.limits.iter().all(|l| l.used <= l.provided)
    };
    let mut kept: Vec<Change> = Vec::new();
    let mut held: Vec<usize> = Vec::new();
    let mut out = Vec::new();
    for Made {
        mut goal,
        offer,
        military,
    } in made
    {
        let recruit =
            Change::Commission(crate::Target::Building(offer.building), offer.organization);
        let mut with = kept.clone();
        with.push(recruit);
        if fits(&with) {
            kept = with;
            out.push(goal);
            continue;
        }
        // Only a goal for fighting strength makes room: one born of a
        // request would have to recruit what builds a settlement centre,
        // which AA has none of.
        if !military {
            continue;
        }
        let most = ego.goal_engine.recruiting.replace_company_cv_mult * offer.combat_value;
        let replaced = (picture.organizations.iter().copied())
            .filter(|r| !held.contains(r) && replaceable(picture, *r))
            .map(|r| (combat_value(world, Piece::Organization(r)), r))
            .filter(|&(value, _)| value < most)
            .filter(|&(_, r)| {
                let mut with = kept.clone();
                with.extend([Change::Disband(r), recruit]);
                fits(&with)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let Some((_, r)) = replaced else {
            continue;
        };
        held.push(r);
        kept.extend([Change::Disband(r), recruit]);
        let Work::Order(command) = goal.work else {
            unreachable!("a recruit goal gives an order");
        };
        goal.work = Work::Replace {
            organization: r,
            recruit: command,
        };
        out.push(goal);
    }
    out
}

/// Whether the organization at `r` is one it would disband to make room:
/// it can be disbanded now, and doesn't build, mend or recruit.
fn replaceable(picture: &Picture, r: usize) -> bool {
    let world = picture.world;
    let o = &world.organizations[r];
    let works = o.unpacks.is_some()
        || (world.rules.recruit_lists).contains_key(&o.template)
        || !world.buildable(r).is_empty()
        || (world.survivors(r))
            .any(|u| (world.units[u].fighter.as_ref()).is_some_and(|f| !f.repairs.is_empty()));
    let disband = Command::Disband { organization: r };
    !works && world.check(picture.player, &disband).is_ok()
}

/// The order recruiting `offer` and what its priority is multiplied by
/// for the risk where it lands; none when it has nowhere to be dropped.
fn delivered(planner: &mut Planner, picture: &Picture, offer: &Offer) -> Option<(Command, f32)> {
    let world = picture.world;
    let recruiter = world.buildings[offer.building].position;
    match offer.carried {
        Carried::Out => Some((offer.command.clone(), 1.0)),
        Carried::Air => {
            let to = delivering::drop_at(planner, picture, offer.template, recruiter);
            let player = picture.player;
            log::debug!("{player}: drops {} at {to:?}", offer.template);
            let to = to?;
            let order = Command::Deliver {
                building: offer.building,
                template: offer.template.clone(),
                to,
            };
            Some((order, 1.0))
        }
        // Commissioned, as boats aren't yet sailed, but weighed as landed.
        Carried::Boat => {
            let r = &planner.ego().goal_engine.recruiting;
            let landing = delivering::landing(picture, recruiter, r);
            let harmless = offer.organization.unpacks.is_some() || offer.combat_value <= 0.0;
            let risky = landing.is_some_and(|l| delivering::risky(picture, l, r));
            let risk = match harmless && risky {
                true => r.non_combat_landing_high_risk_multiplier,
                false => 1.0,
            };
            Some((offer.command.clone(), risk))
        }
    }
}

/// Whether `offer` is what `request` asks for.
fn answers(picture: &Picture, request: &RecruitRequest, offer: &Offer) -> bool {
    let world = picture.world;
    let named = request.recruit_ids.as_ref() == Some(offer.template);
    let property = request.property_ids.as_ref().filter(|p| !is_null(p));
    named || property.is_some_and(|p| offer.templates().iter().any(|t| liking::has(world, t, p)))
}

fn is_null(id: &Id) -> bool {
    *id == "null"
}

/// Whether recruiting `offer` gives the side a headquarters.
fn is_hq(picture: &Picture, offer: &Offer) -> bool {
    let rules = &picture.world.rules;
    (rules.logistics.get(&offer.organization.template)).is_some_and(|l| l.attachments.is_some())
}

/// Whether the side has a headquarters of `offer`'s kind with room.
fn hq_with_room(picture: &Picture, offer: &Offer) -> bool {
    let world = picture.world;
    let building = offer
        .organization
        .unpacks
        .as_ref()
        .map(|u| &u.building.template);
    (world.hqs().iter())
        .filter(|h| h.owner == picture.player && Some(&h.building) == building)
        .any(|h| world.free_places(h) > 0)
}

/// What recruiting `offer` is worth as an answer to `asked`.
fn candidate(
    planner: &mut Planner,
    ego: &Ego,
    picture: &Picture,
    offer: &Offer,
    asked: &Asked,
) -> f32 {
    let r = &ego.goal_engine.recruiting;
    let world = picture.world;
    let military = matches!(asked, Asked::Military);
    let (cv_mult, ratio_mult) = match military {
        true => (r.core_cv_multiplier, r.core_cv_ratio_multiplier),
        false => (r.support_cv_multiplier, r.support_cv_ratio_multiplier),
    };
    let cv = offer.combat_value;
    let mut score = cv * cv_mult + cv / offer.cost.max(1.0) * ratio_mult;
    score += offer.worth(ego, picture, liking::Parts::ECONOMIC) * r.economic_value_multiplier;
    score += liking::priority(ego, picture, &offer.templates(), false);
    // The economy's preview counts ammo and oil the side would run short
    // of at what buying them costs.
    let now = picture.money_rate();
    let (_, after) = world.preview(
        picture.player,
        Change::Commission(crate::Target::Building(offer.building), offer.organization),
    );
    let after = after.net.get(crate::economy::money(&world.rules.economy));
    if after < r.insufficient_income_level {
        score -= r.insufficient_income_penalty;
    } else if after < now {
        score -= r.decreased_income_penalty;
    }
    match asked {
        Asked::Military if offer.works() => score -= r.mismatching_builder_penalty,
        Asked::Builder(_) => score += r.matching_builder_bonus,
        _ => {}
    }
    if score > 0.0 {
        score += planner.fuzz(r.candidate_fuzziness);
    }
    score * learnt(planner, ego, picture, offer)
}

/// What it's learnt of recruiting `offer`: its members' kinds, each
/// counting by its share of the combat value, and its own kind.
fn learnt(planner: &Planner, ego: &Ego, picture: &Picture, offer: &Offer) -> f32 {
    let world = picture.world;
    let factor = |kind: &Id| (planner.learning).recruit_factor(kind, world.time, &ego.learning);
    let o = offer.organization;
    if o.lone() {
        return o.members.first().map_or(1.0, |m| factor(&m.template));
    }
    let values: Vec<(f32, f32)> = (o.members.iter())
        .map(|m| {
            let value = world.template_value(&m.template);
            (value, factor(&m.template))
        })
        .collect();
    let total: f32 = values.iter().map(|(v, _)| v).sum();
    let members = match total > 0.0 {
        true => values.iter().map(|(v, f)| v * f).sum::<f32>() / total,
        false if values.is_empty() => 1.0,
        false => values.iter().map(|(_, f)| f).sum::<f32>() / values.len() as f32,
    };
    members * factor(&o.template)
}

/// A goal for each technology its research buildings could start now.
fn research(planner: &mut Planner, picture: &Picture) -> Vec<Goal> {
    let ego = planner.ego();
    let world = picture.world;
    let mut out: Vec<Goal> = Vec::new();
    for b in queueing(ego, picture) {
        for item in world.research_list(b) {
            if world.researchable(picture.player, b, item) != Researchable::Ready {
                continue;
            }
            let key = Key::Research(item.technology.clone());
            if out.iter().any(|g| g.key == key) {
                continue;
            }
            out.push(Goal {
                key,
                priority: ego.goal_engine.research.priority(&item.technology),
                cost: world.research_cost(item),
                work: Work::Order(Command::Research {
                    building: b,
                    technology: item.technology.clone(),
                }),
            });
        }
    }
    out
}

/// A goal for each packed building, to drive it somewhere useful and
/// unpack it there.
fn unpack(planner: &mut Planner, picture: &Picture) -> Vec<Goal> {
    let world = picture.world;
    let u = planner.ego().goal_engine.unpacking.clone();
    let guarded = world.guard_zones(picture.player);
    let mut out = Vec::new();
    for &r in &picture.organizations {
        let o = &world.organizations[r];
        let Some(unpacks) = &o.unpacks else {
            continue;
        };
        let from = world.centre(r);
        let Some(here) = picture.region(from) else {
            continue;
        };
        let island = world.regions.regions[here].island;
        let steps = world.regions.steps(here);
        let mut candidates: Vec<usize> = (steps.iter().enumerate())
            .filter(|(_, s)| s.is_some_and(|s| s <= u.adjacent_region_depth))
            .map(|(i, _)| i)
            .collect();
        let on_island: Vec<usize> = (0..world.regions.regions.len())
            .filter(|&i| island.is_some() && world.regions.regions[i].island == island)
            .collect();
        for _ in 0..u.num_random_regions {
            if on_island.is_empty() {
                break;
            }
            let picked = *crate::pick(&on_island, planner.chance()).expect("not empty");
            if !candidates.contains(&picked) {
                candidates.push(picked);
            }
        }
        let before = planner.economy.unpacking.get(&r).copied();
        candidates.extend(before.filter(|b| !candidates.contains(b)));
        let template = &unpacks.building.template;
        let needs_supply = world.economy_of(template).supply_required;
        let step = placement_step(&unpacks.room);
        let facing = crate::packing::unpack_facing(tgmap::UNPACKED_FACING);
        let fits = |at| {
            (!needs_supply || world.supplied(picture.player, at))
                && unguarded(&guarded, &Obstacle::new(at, facing, unpacks.room))
                && world.room_to_unpack(unpacks, at, tgmap::UNPACKED_FACING)
        };
        let mut best: Option<(f32, usize, [f32; 2])> = None;
        for region in candidates {
            let Some(at) = find_spot(planner, world, region, step, fits) else {
                continue;
            };
            let mut score = u.base_priority
                - picture.enemy[region] * u.enemy_dynamic_influence_mult
                - picture.enemy_static[region] * u.enemy_static_influence_mult;
            score += friendly_bonus(&u, picture, at);
            let travel = crate::distance(from, at) * u.travel_distance_mult;
            score -= libm::powf(travel, u.travel_distance_exponent);
            score += planner.fuzz(u.fuzzy_factor);
            if before == Some(region) {
                score += u.inertia;
            }
            if best.is_none_or(|(b, ..)| score > b) {
                best = Some((score, region, at));
            }
        }
        let Some((priority, region, at)) = best else {
            continue;
        };
        planner.economy.unpacking.insert(r, region);
        // A truck already on its way to a spot that still fits in this
        // region keeps its one order.
        let headed = (o.task.unpack_at)
            .is_some_and(|(spot, _)| world.regions.at(spot) == Some(region) && fits(spot));
        let order = (!headed || planner.fighting.holds(r)).then_some(Command::Unpack {
            organization: r,
            at,
            facing: tgmap::UNPACKED_FACING,
        });
        out.push(Goal {
            key: Key::Unpack(r),
            priority: priority.max(0.001),
            cost: 0.0,
            work: Work::Sent {
                organization: r,
                region,
                order,
                bonus: 0.0,
            },
        });
    }
    out
}

/// What a truck's own buildings near `at` add to unpacking there: those
/// whose region's centre is in reach too, the further the more
/// (`computer-players#unpack-goal`).
fn friendly_bonus(u: &tgdata::sai::Unpacking, picture: &Picture, at: [f32; 2]) -> f32 {
    let world = picture.world;
    let near = |p| crate::distance(p, at) < u.max_distance;
    let nearby: f32 = (picture.buildings.iter())
        .map(|&b| world.buildings[b].position)
        .filter(|&p| {
            near(p)
                && (world.regions.at(p))
                    .and_then(|i| world.regions.regions.get(i))
                    .is_some_and(|region| near(region.centre))
        })
        .map(|p| {
            u.max_friendly_building_bonus_per_building
                * libm::powf(crate::distance(p, at) / u.max_distance, u.distance_exponent)
        })
        .sum();
    nearby.min(u.max_friendly_building_bonus)
}

/// Whether `placed` keeps clear of every guard zone in `zones`, as where
/// each is and how far it reaches (`computer-players#spot-test`).
fn unguarded(zones: &[([f32; 2], f32)], placed: &Obstacle) -> bool {
    !zones.iter().any(|&(at, radius)| {
        let zone = Obstacle::new(at, placed.facing, tgdata::Shape::Circle { radius });
        placed.overlaps(&zone)
    })
}

/// How far apart the points tried for a building whose placement shape
/// is `shape` are: its radius, or its smaller half-side, and at least a
/// tile.
fn placement_step(shape: &tgdata::Shape) -> f32 {
    let size = match *shape {
        tgdata::Shape::Circle { radius } => radius,
        tgdata::Shape::Rect { width, height } => width.min(height) / 2.0,
        tgdata::Shape::Point => 0.0,
    };
    size.max(tgmap::pathing::CELL_SIZE)
}

/// A spot in `region` where `fits`: the first that does of points in
/// rings round its centre, `step` apart and reaching three quarters of the
/// widest region patch, from a ring and angle drawn at random, trying
/// twice (`computer-players#spot-rings`).
pub(super) fn find_spot(
    planner: &mut Planner,
    world: &crate::World,
    region: usize,
    step: f32,
    fits: impl Fn([f32; 2]) -> bool,
) -> Option<[f32; 2]> {
    let centre = world.regions.regions.get(region)?.centre;
    let width = world.pathing.widest_patch() as f32;
    let rings = (0.75 * width / step).ceil() as usize;
    for _ in 0..2 {
        let first = crate::pick_index(planner.chance(), rings + 1).expect("one or more");
        let angle = planner.chance() * std::f32::consts::TAU;
        for k in (first..=rings).chain(0..first) {
            let points = (6 * k).max(1);
            for i in 0..points {
                let a = angle + i as f32 / points as f32 * std::f32::consts::TAU;
                let radius = k as f32 * step;
                let at = crate::at_angle(centre, a, radius);
                if world.regions.at(at) == Some(region) && fits(at) {
                    return Some(at);
                }
            }
        }
    }
    None
}

/// A goal for each detached company that isn't fighting, to attach it to
/// a headquarters with room.
fn attach(planner: &mut Planner, picture: &Picture) -> Vec<Goal> {
    let ego = planner.ego();
    let world = picture.world;
    let a = &ego.goal_engine.attach;
    let mut out = Vec::new();
    for r in world.detached(picture.player) {
        if !a.attach_when_engaged && !world.organizations[r].engaged.is_empty() {
            continue;
        }
        if world.attaches_to(r).is_none() {
            continue;
        }
        let templates = picture.templates(Piece::Organization(r));
        let priority = world.full_value(r) * a.cv_multiplier
            + liking::priority(ego, picture, &templates, true);
        out.push(Goal {
            key: Key::Attach(r),
            priority,
            cost: 0.0,
            // It leaves the company on whatever goal it serves
            // ([computer-players#attach-goal]).
            //
            // [computer-players#attach-goal]: ../../../../docs/spec/computer-players.toml
            work: Work::Order(Command::Attach { organization: r }),
        });
    }
    out
}

/// A goal for each region where it builds: the building weighed heaviest
/// at the spot it finds there that a builder of its own can put up, sent
/// to a builder not busy, or kept by the one at work on its site; and the
/// builders it asks for.
fn construct(planner: &mut Planner, picture: &Picture) -> (Vec<Goal>, Vec<Id>) {
    let ego = planner.held_ego();
    let c = &ego.goal_engine.construction;
    let world = picture.world;
    let has: Vec<usize> = (picture.organizations.iter().copied())
        .filter(|&r| world.organizations[r].unpacks.is_none() && !world.buildable(r).is_empty())
        .collect();
    let builders: Vec<usize> = (has.iter().copied())
        .filter(|&r| {
            let task = &world.organizations[r].task;
            // One standing by what it can't work on, such as a building
            // since taken from its side, is free.
            let mends = |piece| world.mend_target(r, piece).is_some();
            let busy = task.build.is_some() || task.mending.is_some_and(mends);
            // A recover order held for it would end its work.
            !busy || planner.fighting.holds(r)
        })
        .collect();
    let buildable = buildable(&ego, picture, &has);
    let cities = city_zones(world);
    let weigh = |template: &Id, at: [f32; 2]| {
        building_worth(&ego, picture, template, at)
            + defence_bonus(&ego, picture, &cities, template, at)
    };
    // The regions it builds in: those holding anything of its, or a
    // building it builds to defend, supplied or not, since supply is the
    // spot's to meet.
    let mut by_region: std::collections::BTreeSet<usize> = Default::default();
    if c.construct_in_all_regions {
        let organizations = picture.organizations.iter();
        by_region.extend(organizations.filter_map(|&r| picture.region_of(r)));
    }
    for &b in &picture.buildings {
        let building = &world.buildings[b];
        let template = &building.template;
        let recruits = world.rules.recruit_lists.contains_key(template);
        let researches = world.rules.research_lists.contains_key(template);
        let city = world.settlement_of(b).is_some();
        let defended = c.construct_in_all_regions
            || (c.construct_to_defend_recruiters && recruits)
            || (c.construct_to_defend_research && researches)
            || (c.construct_to_defend_cities && city);
        if !defended {
            continue;
        }
        by_region.extend(picture.region(building.position));
    }
    let can_build = |template: &Id| has.iter().any(|&r| world.buildable(r).contains(template));
    let guarded = world.guard_zones(picture.player);
    let (mut out, mut wanted) = (Vec::new(), Vec::new());
    for region in by_region {
        let reaches = |r: usize| liking::distance_to(picture, r, region, false).is_some();
        // A site of the building it settled on, still going up at its
        // spot, keeps the choice and is worked on rather than built again.
        let kept = (planner.economy.sites.get(&region))
            .and_then(|(template, at)| Some((template.clone(), site_at(picture, template, *at)?)));
        if let Some((template, b)) = kept {
            let piece = Piece::Building(b);
            let priority = weigh(&template, world.buildings[b].position);
            let key = Key::Construct(region);
            let works = |r: usize| {
                world.organizations[r].task.mending == Some(piece)
                    && world.mend_target(r, piece).is_some()
            };
            // One at work on it stays, unless another goal has it there and
            // there's one free to join it.
            let at_work = || has.iter().copied().filter(|&r| works(r));
            let kept = at_work().find(|&r| planner.serving_of(r).is_none_or(|k| *k == key));
            let free = || {
                (builders.iter().copied())
                    .find(|&r| reaches(r) && world.mend_target(r, piece).is_some())
            };
            let Some(r) = kept.or_else(free).or_else(|| at_work().next()) else {
                continue;
            };
            // computer-players#construct-in-progress
            let bonus = match works(r) {
                true => c.construct_in_progress_bonus,
                false => 0.0,
            };
            let again = !works(r) || planner.fighting.holds(r);
            let order = again.then_some(Command::Repair {
                organization: r,
                piece,
            });
            out.push(Goal {
                key,
                priority,
                cost: 0.0,
                work: Work::Sent {
                    organization: r,
                    region,
                    order,
                    bonus,
                },
            });
            continue;
        }
        // Each building weighed at the spot it finds for it here: the
        // heaviest of all, and the heaviest its own builders can build.
        let mut best: Option<(f32, &Id)> = None;
        let mut own: Option<(f32, &Id, [f32; 2])> = None;
        for template in &buildable {
            let Some(at) = spot_for(planner, picture, &guarded, region, template) else {
                continue;
            };
            let weight = weigh(template, at);
            if weight <= 0.0 {
                continue;
            }
            if best.is_none_or(|(b, _)| weight > b) {
                best = Some((weight, template));
            }
            if can_build(template) && own.is_none_or(|(b, ..)| weight > b) {
                own = Some((weight, template, at));
            }
        }
        // The best of all needing a builder it hasn't got asks for one.
        if let Some((_, template)) = best
            && own.is_none_or(|(_, t, _)| t != template)
        {
            wanted.push(template.clone());
        }
        let Some((weight, template, at)) = own else {
            continue;
        };
        let Some(&r) =
            (builders.iter()).find(|&&r| reaches(r) && world.buildable(r).contains(template))
        else {
            continue;
        };
        planner.economy.sites.insert(region, (template.clone(), at));
        // Build flares on places in the region raise whichever it builds,
        // until its site stands.
        let flared = (planner.flares.heeded().iter())
            .filter(|f| f.asks == Asks::Build && f.on.is_none() && f.region == Some(region));
        out.push(Goal {
            key: Key::Construct(region),
            priority: weight + strongest(flared),
            cost: world.site_cost(template),
            work: Work::Sent {
                organization: r,
                region,
                order: Some(Command::Build {
                    organization: r,
                    template: template.clone(),
                    at,
                    facing: tgmap::UNPACKED_FACING,
                }),
                bonus: 0.0,
            },
        });
    }
    (out, wanted)
}

/// A spot in `region` for a building of `template`, with room for it, clear
/// of the enemy guard zones `guarded`, and in its side's supply where it
/// has to be.
fn spot_for(
    planner: &mut Planner,
    picture: &Picture,
    guarded: &[([f32; 2], f32)],
    region: usize,
    template: &Id,
) -> Option<[f32; 2]> {
    let world = picture.world;
    let c = &planner.ego().goal_engine.construction;
    let needs_supply = c.construct_in_supply_only || world.economy_of(template).supply_required;
    let shape = (world.rules.buildable.get(template))
        .and_then(|b| b.obstacle.as_ref())
        .map_or(tgdata::Shape::Point, |o| o.shape);
    let placed = shape.padded(world.rules.building_padding);
    let facing = crate::packing::unpack_facing(tgmap::UNPACKED_FACING);
    let fits = |at: [f32; 2]| {
        (!needs_supply || world.supplied(picture.player, at))
            && unguarded(guarded, &Obstacle::new(at, facing, placed))
            && world.room_to_build(picture.player, template, at, tgmap::UNPACKED_FACING)
    };
    find_spot(planner, world, region, placement_step(&placed), fits)
}

/// Every building its side could build: what its builders `has` can
/// build, and what those its buildings offer now could.
fn buildable(ego: &Ego, picture: &Picture, has: &[usize]) -> Vec<Id> {
    let world = picture.world;
    let mut all: Vec<Id> = Vec::new();
    let offered = (offers(ego, picture).into_iter())
        .flat_map(|o| o.organization.members.iter())
        .flat_map(|m| m.fighter.iter().flat_map(|f| f.builds.iter().cloned()));
    for template in has.iter().flat_map(|&r| world.buildable(r)).chain(offered) {
        if !all.contains(&template) && !world.barred(picture.player, &template) {
            all.push(template);
        }
    }
    all
}

/// What a building of `template` at `at` is worth to it to build.
fn building_worth(ego: &Ego, picture: &Picture, template: &Id, at: [f32; 2]) -> f32 {
    let one = liking::to_build(picture.world, template, Some(at));
    let parts = liking::Parts::KEPT;
    liking::worth(ego, picture, picture.player, parts, &[one])
        + liking::priority(ego, picture, &[template], false)
}

/// Each city centre standing, with its zone.
fn city_zones(world: &crate::World) -> Vec<(usize, std::sync::Arc<tgmap::Zone>)> {
    (world.buildings.iter().enumerate())
        .filter(|(_, b)| !b.gone())
        .filter_map(|(c, b)| Some((c, world.pathing.zone(b.position, b.zone?))))
        .collect()
}

/// What a building of `template` at `at` gains as a defence: in its own
/// side's supply, and in a city's zone, less the more of its side's and
/// allies' buildings already defend that city
/// (`computer-players#defence-bonuses`).
fn defence_bonus(
    ego: &Ego,
    picture: &Picture,
    cities: &[(usize, std::sync::Arc<tgmap::Zone>)],
    template: &Id,
    at: [f32; 2],
) -> f32 {
    let world = picture.world;
    if !defends(world, template) {
        return 0.0;
    }
    let c = &ego.goal_engine.construction;
    let player = picture.player;
    let mut bonus = 0.0;
    // An ally's supply doesn't count here.
    let supplied = (world.buildings.iter())
        .any(|b| b.owner == player && b.supply.zone.as_ref().is_some_and(|z| z.holds(at)));
    if supplied {
        bonus += c.construct_supply_defense_bonus;
    }
    if let Some((city, zone)) = cities.iter().find(|(_, z)| z.holds(at)) {
        let defenders = (world.occupying(*city, zone, |_| true))
            .filter(|&(t, _)| match t {
                crate::Target::Building(b) => {
                    let building = &world.buildings[b];
                    world.sides.friendly(player, building.owner)
                        && !building.constructing
                        && world
                            .regiment_of(crate::targets::Thing::Building(b))
                            .is_none()
                }
                crate::Target::Unit(_) => false,
            })
            .count();
        let n = 1.0 + defenders as f32;
        bonus += c.construct_city_defense_max_bonus
            * libm::powf(1.0 / n, c.construct_city_defense_exponent);
    }
    bonus
}

/// Whether a building of `template` is a defence: it has strength of its
/// own or in the aircraft it keeps, or defends itself
/// (`computer-players#defence-buildings`).
fn defends(world: &crate::World, template: &Id) -> bool {
    let rules = &world.rules;
    let stocked = (rules.airfields.get(template))
        .is_some_and(|a| a.stock.iter().any(|s| world.template_value(s) > 0.0));
    world.template_value(template) > 0.0
        || stocked
        || (rules.buildable.get(template)).is_some_and(|b| b.fighter.notice.is_some())
}

/// Its site of a building of `template` at `at`, if one stands there.
fn site_at(picture: &Picture, template: &Id, at: [f32; 2]) -> Option<usize> {
    let world = picture.world;
    (picture.buildings.iter().copied())
        .find(|&b| world.buildings[b].constructing && stands_at(world, b, template, at))
}

/// Whether the building it settled on for `region` has been placed at its
/// spot, still going up or not.
pub(super) fn site_placed(planner: &Planner, picture: &Picture, region: usize) -> bool {
    (planner.economy.sites.get(&region)).is_some_and(|(template, at)| {
        (picture.buildings.iter()).any(|&b| stands_at(picture.world, b, template, *at))
    })
}

/// Whether the building at `b` is one of `template` placed at `at`.
fn stands_at(world: &crate::World, b: usize, template: &Id, at: [f32; 2]) -> bool {
    let building = &world.buildings[b];
    building.template == *template
        && crate::within(building.position, at, tgmap::pathing::CELL_SIZE / 2.0)
}

#[cfg(test)]
mod tests {
    use tgdata::Id;

    use crate::testing;

    #[test]
    fn a_defence_gains_in_its_own_supply_and_less_in_a_city_already_defended() {
        let mut w = crate::construction::tests::engineers();
        let at = [20.0, 20.0];
        let bonus = |w: &crate::World, template: &str| {
            let picture = super::Picture::new(w, 1, &mut Vec::new());
            let cities = super::city_zones(w);
            let ego = tgdata::sai::Ego::default();
            super::defence_bonus(&ego, &picture, &cities, &Id::from(template), at)
        };
        let bunker = w.rules.buildable.get_mut(&Id::from("bunker")).unwrap();
        bunker.fighter.notice = Some(5.0);
        assert_eq!(bonus(&w, "bunker"), 0.0);
        // Its enemy's supply is no help.
        let zone = |w: &crate::World| Some(w.pathing.zone(at, 10.0));
        w.add_buildings(&[testing::building(20, 2, [60.0, 60.0])]);
        let theirs = w.buildings.len() - 1;
        w.buildings[theirs].supply.zone = zone(&w);
        assert_eq!(bonus(&w, "bunker"), 0.0);
        w.buildings[theirs].owner = 1;
        assert_eq!(bonus(&w, "bunker"), 400.0);
        // A building that isn't a defence gains nothing.
        assert_eq!(bonus(&w, "house"), 0.0);
        // Anyone's city adds, less for each armed building of its side's
        // already there.
        let mut centre = testing::building(21, 2, at);
        centre.zone = Some(10.0);
        w.add_buildings(&[centre]);
        assert_eq!(bonus(&w, "bunker"), 600.0);
        testing::rate(&mut w, "tower", 50.0);
        w.add_buildings(&[testing::building_of("tower", 22, 1, [24.0, 20.0])]);
        assert_eq!(bonus(&w, "bunker"), 500.0);
    }

    #[test]
    fn a_truck_counts_its_buildings_whose_region_centre_is_in_reach() {
        let mut w = testing::economy();
        let side = w.pathing.size();
        let centre = |x: f32| tgmap::Region {
            centre: [x, side / 2.0],
            neighbours: Vec::new(),
            island: None,
        };
        let regions = vec![centre(side / 4.0), centre(side * 3.0 / 4.0)];
        w.regions = std::sync::Arc::new(tgmap::Regions::laid_out(&w.pathing, regions));
        let u = tgdata::sai::Unpacking::default();
        let bonus = |w: &crate::World, at| {
            let picture = super::Picture::new(w, 1, &mut Vec::new());
            super::friendly_bonus(&u, &picture, at)
        };
        // Just inside the left half, 20 from a spot in the right half.
        let near = [side / 2.0 - 1.0, side / 2.0];
        w.buildings[0].position = near;
        let at = [near[0] + 20.0, near[1]];
        // Its region's centre is too far from the spot.
        assert_eq!(bonus(&w, at), 0.0);
        // In reach of a spot in its own half, the further the more.
        let at = [near[0] - 15.0, near[1]];
        assert_eq!(bonus(&w, at), 100.0);
    }
}
