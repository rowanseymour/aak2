use std::sync::Arc;

use data::sai::{
    ActorPreference, ActorPriority, Ego, Filter, GoalPriority, Profile, RecruitRequest,
    TechPriority,
};
use data::{Id, Statistic};
use map::{Region, Regions};

use super::fighting::Told;
use super::planner::{Goal, Key, Member, Wanted, Work};
use crate::testing::{self, kind, rate};
use crate::{Command, ComputerPlayer, Piece, Planner, Turns, World};

/// Two regions, the left half of the map and the right, next to each
/// other.
fn halves(w: &mut World) {
    let side = w.pathing.size();
    let at = |x: f32, next: usize| Region {
        centre: [x, side / 2.0],
        neighbours: vec![(next, side / 2.0)],
        island: None,
    };
    let regions = vec![at(side / 4.0, 1), at(side * 3.0 / 4.0, 0)];
    w.regions = Arc::new(Regions::laid_out(&w.pathing, regions));
}

/// A mood that weighs goals as they come, with no random amounts.
pub(super) fn mood() -> Ego {
    let mut ego = Ego::default();
    let settings = &mut ego.goal_engine.general_settings;
    settings.fuzziness = 0.0;
    settings.goal_inertia = 0.0;
    ego.goal_engine.recruiting.candidate_fuzziness = 0.0;
    ego.goal_engine.unpacking.fuzzy_factor = 0.0;
    ego.goal_engine.exploration.deep_goals.fuzzy_factor = 0.0;
    ego.goal_engine.exploration.air_recon_goals.fuzzy_factor = 0.0;
    // However little it earns.
    ego.goal_engine.recruiting.insufficient_income_level = f32::MIN;
    // Its worlds have no supply, which isn't to raise its attacks.
    ego.goal_engine.offensive_cv.no_primary_supply_bonus = 0.0;
    // Nor does it give its allies money, but in [`gives`].
    ego.goal_engine.give.resource_without_request_base_priority = f32::MIN;
    ego
}

pub(super) fn planner(moods: Vec<Ego>) -> Planner {
    Planner::new(Arc::new(profile(moods)), 1, 0.0)
}

/// A profile of `moods` with no fuzziness, room for 100 plan and 40
/// reaction orders a think, that sends air attacks.
fn profile(moods: Vec<Ego>) -> Profile {
    Profile {
        id: Id::from("test_sai"),
        name: "Test AI".into(),
        ego_fuzziness: 0.0,
        max_ge_commands: 100,
        max_rai_commands: 40,
        command_max_delay: 0.05,
        command_max_total_delay: 5.0,
        plan_gap: 2.0,
        strength_refresh: 10.0,
        react_gap: 0.2,
        moods,
        sends_air_attacks: true,
        stops_when_lost: false,
        explored_share: 0.1,
    }
}

/// Has a computer player think alone on its machine, giving its orders
/// at once.
trait Thinks {
    fn thought(&mut self, w: &World, player: u32) -> Vec<Command>;
}

impl Thinks for Planner {
    fn thought(&mut self, w: &World, player: u32) -> Vec<Command> {
        let batches = self.think(w, player, &mut Turns::default());
        batches.into_iter().flat_map(|b| b.orders).collect()
    }
}

/// [`halves`], with soldiers rated as riflemen doing 50.
fn rated_halves(w: &mut World) {
    halves(w);
    rate(w, "soldier", 50.0);
}

/// Has `ego` like `actor` by `value`.
fn likes(ego: &mut Ego, actor: &str, value: f32) {
    ego.goal_engine.actor_priority.push(ActorPriority {
        actor_ids: Some(Id::from(actor)),
        value,
        ..Default::default()
    });
}

/// Has `ego`'s explore goals favour `actor` by `value`.
fn scouts(ego: &mut Ego, actor: &str, value: f32) {
    ego.goal_engine.goal_priority.push(GoalPriority {
        goal_ids: Some(Id::from("EXPLORE")),
        actor_preference: vec![data::sai::ActorPreference {
            actor_ids: Some(Id::from(actor)),
            value,
            ..Default::default()
        }],
        ..Default::default()
    });
}

/// Asks for one of whatever has `property`, liking it by `value`.
fn asks_for(ego: &mut Ego, property: &str, value: f32) {
    let property = Some(Id::from(property));
    ego.goal_engine
        .recruiting
        .specific_recruit_request
        .push(RecruitRequest {
            property_ids: property.clone(),
            ..Default::default()
        });
    ego.goal_engine.actor_priority.push(ActorPriority {
        property_ids: property,
        value,
        ..Default::default()
    });
}

/// [`testing::economy`]'s HQ, whose trucks are oil trucks, cut into
/// halves.
fn base() -> World {
    let mut w = testing::economy();
    w.rules.kinds.insert(Id::from("truck"), kind(&["oil"]));
    // With room for the buildings it raises.
    let house = w.rules.economies.get_mut(&Id::from("house")).unwrap();
    house.production.set("building_limit_provided", 10.0);
    halves(&mut w);
    w
}

#[test]
fn it_recruits_what_its_mood_asks_for() {
    let mut w = base();
    let mut ego = mood();
    asks_for(&mut ego, "oil", 250.0);
    let mut p = planner(vec![ego]);
    let orders = p.thought(&w, 1);
    assert_eq!(orders, [testing::commission(0, "truck")]);
    // One at a time: the HQ's queue is full until it's out.
    w.apply(1, orders[0].clone()).unwrap();
    w.time += 30.0;
    assert_eq!(p.thought(&w, 1), []);
}

/// The seconds each batch `p` gives at `w` for player `player` waits,
/// sharing `turns`: 1 for a plan's, 0.5 for a reaction's.
fn waits(p: &mut Planner, w: &World, player: u32, turns: &mut Turns) -> Vec<f32> {
    (p.think(w, player, turns).iter()).map(|b| b.wait).collect()
}

/// A planner whose plans' orders wait a second and reactions' half one,
/// its strength refreshed too seldom to hold a plan back.
fn waiting_planner() -> Planner {
    staggered_planner(0.0)
}

/// [`waiting_planner`], its second thinks coming `stagger` of a period
/// early.
fn staggered_planner(stagger: f32) -> Planner {
    let mut ego = mood();
    ego.goal_engine.general_settings.reaction_time = 1.0;
    ego.reactive_ai.reaction_time = 0.5;
    let seldom = Profile {
        strength_refresh: 3600.0,
        ..profile(vec![ego])
    };
    Planner::new(Arc::new(seldom), 1, stagger)
}

#[test]
fn a_side_that_has_lost_plays_on_unless_the_game_stops_it() {
    let mut w = base();
    w.lose(1);
    let mut ego = mood();
    asks_for(&mut ego, "oil", 250.0);
    let mut p = planner(vec![ego.clone()]);
    assert_eq!(p.thought(&w, 1), [testing::commission(0, "truck")]);
    let stops = Profile {
        stops_when_lost: true,
        ..profile(vec![ego])
    };
    let mut p = Planner::new(Arc::new(stops), 1, 0.0);
    assert_eq!(p.thought(&w, 1), []);
}

// computer-players#defeated-keeps-thinking
#[test]
fn a_side_with_nothing_left_that_has_not_lost_plays_on_unless_the_game_stops_it() {
    let mut w = base();
    w.rules.sustaining.clear();
    let mut ego = mood();
    asks_for(&mut ego, "oil", 250.0);
    let stops = Profile {
        stops_when_lost: true,
        ..profile(vec![ego.clone()])
    };
    let mut stopped = Planner::new(Arc::new(stops), 1, 0.0);
    assert!(w.has_nothing_left(1));
    assert_eq!(w.outcome(1), crate::Outcome::Playing);
    let recruits = [testing::commission(0, "truck")];
    assert_eq!(planner(vec![ego]).thought(&w, 1), recruits);
    assert_eq!(stopped.thought(&w, 1), []);
    // It starts once it has something again.
    let hq = w.buildings[0].template.clone();
    w.rules.sustaining.insert(hq);
    assert!(!w.has_nothing_left(1));
    assert_eq!(stopped.thought(&w, 1), recruits);
}

#[test]
fn computer_players_on_one_machine_think_first_a_tick_apart_then_a_gap_apart() {
    let mut w = base();
    let mut turns = Turns::default();
    let (mut p, mut q) = (waiting_planner(), waiting_planner());
    assert_eq!(waits(&mut p, &w, 1, &mut turns), [1.0, 0.5]);
    assert_eq!(waits(&mut q, &w, 2, &mut turns), []);
    w.time += crate::TICK;
    assert_eq!(waits(&mut p, &w, 1, &mut turns), []);
    assert_eq!(waits(&mut q, &w, 2, &mut turns), [1.0, 0.5]);
    // Both react every 2 seconds, held 0.2 apart.
    w.time += 2.0 - crate::TICK;
    assert_eq!(waits(&mut p, &w, 1, &mut turns), [0.5]);
    assert_eq!(waits(&mut q, &w, 2, &mut turns), []);
    w.time += 0.2 - crate::TICK;
    assert_eq!(waits(&mut q, &w, 2, &mut turns), []);
    w.time += crate::TICK;
    assert_eq!(waits(&mut q, &w, 2, &mut turns), [0.5]);
}

// computer-players#think-staggering
#[test]
fn second_plans_and_reactions_come_early_by_the_stagger_then_every_period() {
    for stagger in [0.25, 0.5, 0.75] {
        let mut w = base();
        let mut turns = Turns::default();
        let mut p = staggered_planner(stagger);
        assert_eq!(waits(&mut p, &w, 1, &mut turns), [1.0, 0.5]);
        // Reactions come every 2 seconds and plans every 30.
        let second = 2.0 * (1.0 - stagger);
        for due in [second, second + 2.0] {
            w.time = due - crate::TICK;
            assert_eq!(waits(&mut p, &w, 1, &mut turns), []);
            w.time = due;
            assert_eq!(waits(&mut p, &w, 1, &mut turns), [0.5]);
        }
        let second = 30.0 * (1.0 - stagger);
        for due in [second, second + 30.0] {
            w.time = due - crate::TICK;
            assert!(!waits(&mut p, &w, 1, &mut turns).contains(&1.0));
            w.time = due;
            assert!(waits(&mut p, &w, 1, &mut turns).contains(&1.0));
        }
    }
}

#[test]
fn a_plan_held_back_by_the_gap_moves_its_schedule_back() {
    let mut w = base();
    let mut turns = Turns::default();
    let (mut p, mut q) = (waiting_planner(), waiting_planner());
    let plans = |b: Vec<f32>| b.contains(&1.0);
    assert!(plans(waits(&mut p, &w, 1, &mut turns)));
    w.time += crate::TICK;
    assert!(plans(waits(&mut q, &w, 2, &mut turns)));
    // Both next a period on, a tick apart; the second is held the gap
    // after the first.
    w.time += 30.0 - crate::TICK;
    assert!(plans(waits(&mut p, &w, 1, &mut turns)));
    assert!(!plans(waits(&mut q, &w, 2, &mut turns)));
    w.time += crate::TICK;
    assert!(!plans(waits(&mut q, &w, 2, &mut turns)));
    w.time += 2.0 - crate::TICK;
    assert!(plans(waits(&mut q, &w, 2, &mut turns)));
    let held = w.time;
    // Its next comes a period after it actually planned.
    w.time = held + 30.0 - crate::TICK;
    assert!(!plans(waits(&mut q, &w, 2, &mut turns)));
    w.time = held + 30.0;
    assert!(plans(waits(&mut q, &w, 2, &mut turns)));
}

/// Whether `p` plans for player 1 on `w`, `after` seconds on.
fn plans_after(p: &mut Planner, w: &mut World, turns: &mut Turns, after: f32) -> bool {
    w.time += after;
    waits(p, w, 1, turns).contains(&1.0)
}

// computer-players#early-immediate-thinks
#[test]
fn early_on_a_finished_building_brings_a_plan_the_gap_after() {
    let mut w = base();
    let mut turns = Turns::default();
    let mut p = waiting_planner();
    let b = (w.buildings.iter()).position(|b| b.owner == 1).unwrap();
    w.buildings[b].constructing = true;
    assert!(plans_after(&mut p, &mut w, &mut turns, 0.0));
    assert!(!plans_after(&mut p, &mut w, &mut turns, 5.0));
    w.buildings[b].constructing = false;
    assert!(!plans_after(&mut p, &mut w, &mut turns, crate::TICK));
    assert!(!plans_after(&mut p, &mut w, &mut turns, 2.0 - crate::TICK));
    assert!(plans_after(&mut p, &mut w, &mut turns, crate::TICK));
    // Its next is a period after that.
    assert!(!plans_after(&mut p, &mut w, &mut turns, 30.0 - crate::TICK));
    assert!(plans_after(&mut p, &mut w, &mut turns, crate::TICK));
}

/// Puts a settlement marker of id `id` at `at`.
fn mark(w: &mut World, id: u32, at: [f32; 2]) {
    w.rules.zones.reserving.insert(Id::from("marker"));
    prop(w, id, "marker", at);
}

/// Puts a marker of id `id` for some building at `at`.
fn prop(w: &mut World, id: u32, template: &str, at: [f32; 2]) {
    w.props.push(crate::Prop {
        id,
        template: template.into(),
        owner: None,
        position: at,
        facing: [0.0, -1.0],
        died: None,
        gone: false,
        marker: Some(map::Marker {
            obstacle: None,
            under: None,
        }),
    });
}

/// Has player 1 see the ground round `at` from now on.
fn watch(w: &mut World, at: [f32; 2]) {
    w.fog.see(1, at, 1.0);
}

/// [`base`] under full fog, and somewhere player 1 hasn't seen.
fn dark_base() -> (World, [f32; 2]) {
    let mut w = base();
    w.set_fog(data::FogSetting::Full);
    let side = w.pathing.size() as usize;
    let at = (0..side * side)
        .map(|i| [(i % side) as f32 + 0.5, (i / side) as f32 + 0.5])
        .find(|&at| w.seen(1, at) == crate::Seen::Unexplored);
    (w, at.unwrap())
}

/// Whether seeing `at` on `w` brings `p`'s plan forward, 5 seconds into
/// the match.
fn seeing_brings_a_plan(w: &mut World, at: [f32; 2]) -> bool {
    let mut turns = Turns::default();
    let mut p = waiting_planner();
    assert!(plans_after(&mut p, w, &mut turns, 0.0));
    assert!(!plans_after(&mut p, w, &mut turns, 5.0));
    watch(w, at);
    assert!(!plans_after(&mut p, w, &mut turns, crate::TICK));
    plans_after(&mut p, w, &mut turns, 2.0)
}

// computer-players#early-immediate-thinks
#[test]
fn early_on_a_free_settlement_marker_first_seen_brings_a_plan_the_gap_after() {
    let (mut w, at) = dark_base();
    mark(&mut w, 900, at);
    assert!(seeing_brings_a_plan(&mut w, at));
}

// computer-players#early-immediate-thinks
#[test]
fn early_on_other_things_seen_bring_no_plan() {
    // New ground alone.
    let (mut w, at) = dark_base();
    assert!(!seeing_brings_a_plan(&mut w, at));
    // A marker for something else, such as a mine.
    let (mut w, at) = dark_base();
    prop(&mut w, 900, "gold", at);
    assert!(!seeing_brings_a_plan(&mut w, at));
    // A settlement marker built on.
    let (mut w, at) = dark_base();
    mark(&mut w, 900, at);
    w.props[0].marker.as_mut().unwrap().under = Some(99);
    assert!(!seeing_brings_a_plan(&mut w, at));
    // One on ground explored before, as in a saved game.
    let (mut w, at) = dark_base();
    mark(&mut w, 900, at);
    let all = vec![true; w.explored(1).len()];
    w.explore_as_saved(&[(1, all)].into());
    assert!(!seeing_brings_a_plan(&mut w, at));
}

// computer-players#early-immediate-thinks
#[test]
fn a_settlement_marker_seen_while_switched_off_is_no_news_after() {
    let (mut w, at) = dark_base();
    mark(&mut w, 900, at);
    let mut turns = Turns::default();
    let mut p = waiting_planner();
    assert!(plans_after(&mut p, &mut w, &mut turns, 0.0));
    w.triggers.computer.off_for_sides.insert(1);
    watch(&mut w, at);
    assert!(!plans_after(&mut p, &mut w, &mut turns, 5.0));
    w.triggers.computer.off_for_sides.remove(&1);
    assert!(!plans_after(&mut p, &mut w, &mut turns, crate::TICK));
    assert!(!plans_after(&mut p, &mut w, &mut turns, 5.0));
}

// computer-players#early-immediate-thinks
#[test]
fn late_or_with_more_settlements_a_finished_building_waits_for_its_plan() {
    // Whether finishing a building at `time` brings a plan forward.
    let finishing = |w: &mut World, time: f32| {
        let mut turns = Turns::default();
        let mut p = waiting_planner();
        w.time = time - 1.0;
        let b = (w.buildings.iter()).position(|b| b.owner == 1).unwrap();
        w.buildings[b].constructing = true;
        assert!(plans_after(&mut p, w, &mut turns, 0.0));
        w.buildings[b].constructing = false;
        assert!(!plans_after(&mut p, w, &mut turns, 1.0));
        plans_after(&mut p, w, &mut turns, 5.0)
    };
    // The time the profile gives is still in time.
    assert!(finishing(&mut base(), 600.0));
    assert!(!finishing(&mut base(), 600.0 + crate::TICK));
    let holding = |settlements: u32| {
        let mut w = base();
        let centre = (w.buildings.iter()).find(|b| b.owner == 1).unwrap().id;
        w.settlements = (0..settlements)
            .map(|id| map::Settlement {
                id,
                template: Id::from("settlement"),
                owner: 1,
                centre,
                structures: Vec::new(),
                walls: Vec::new(),
                layout: None,
            })
            .collect();
        w
    };
    assert!(finishing(&mut holding(2), 10.0));
    assert!(!finishing(&mut holding(3), 10.0));
}

#[test]
fn a_refresh_of_strength_holds_a_plan_back_like_another_plan() {
    let mut w = base();
    let mut turns = Turns::default();
    let mut ego = mood();
    ego.goal_engine.general_settings.reaction_time = 1.0;
    ego.reactive_ai.reaction_time = 0.5;
    let refreshing = Profile {
        strength_refresh: 9.5,
        ..profile(vec![ego])
    };
    let mut p = Planner::new(Arc::new(refreshing), 1, 0.0);
    let plans = |b: Vec<f32>| b.contains(&1.0);
    assert!(plans(waits(&mut p, &w, 1, &mut turns)));
    // The third refresh comes at 28.5, so the plan due at 30 waits the gap.
    for t in [9.5, 19.0, 28.5, 30.0, 30.5 - crate::TICK] {
        w.time = t;
        assert!(!plans(waits(&mut p, &w, 1, &mut turns)));
    }
    w.time = 30.5;
    assert!(plans(waits(&mut p, &w, 1, &mut turns)));
}

#[test]
fn with_no_moods_it_does_nothing() {
    assert_eq!(planner(vec![]).thought(&base(), 1), []);
}

#[test]
fn it_recruits_nothing_its_mood_doesnt_like() {
    let w = base();
    let mut ego = mood();
    asks_for(&mut ego, "oil", -100.0);
    assert_eq!(planner(vec![ego]).thought(&w, 1), []);
}

#[test]
fn it_saves_for_what_it_cant_yet_pay_for() {
    let mut w = base();
    w.set_stockpile(1, 100.0);
    let mut ego = mood();
    asks_for(&mut ego, "oil", 250.0);
    // It earns enough within the time it saves for.
    ego.goal_engine.resource_management.saving_time_limit = 3600.0;
    assert_eq!(planner(vec![ego]).thought(&w, 1), []);
}

// computer-players#goal-payment
#[test]
fn it_spends_what_it_has_while_its_income_is_negative() {
    let mut w = base();
    // Just what a truck costs.
    w.set_stockpile(1, 250.0);
    let mut ego = mood();
    asks_for(&mut ego, "oil", 250.0);
    // Short of ammo, the HQ buys it for more money than it earns.
    let house = w.rules.economies.get_mut(&Id::from("house")).unwrap();
    house.upkeep.set("ammo", 40.0);
    assert_eq!(planner(vec![ego.clone()]).thought(&w, 1).len(), 1);
    // But it can't count on any to come.
    w.set_stockpile(1, 249.0);
    let mut p = planner(vec![ego]);
    assert!(p.thought(&w, 1).is_empty());
    assert!(!p.carried_out(&Key::Recruit(Id::from("truck"), 1)));
}

/// A mood that counts on an hour's income.
fn saves() -> Ego {
    let mut ego = mood();
    ego.goal_engine.resource_management.saving_time_limit = 3600.0;
    ego
}

/// Has each house of [`builder`]'s bring its side money.
fn earns(w: &mut World) {
    let house = w.rules.economies.entry(Id::from("house")).or_default();
    house.production.set("money", 10.0);
}

/// A goal to recruit [`base`]'s `nth` truck, costing `cost`.
fn truck_goal(nth: u32, priority: f32, cost: f32) -> Goal {
    Goal {
        key: Key::Recruit(Id::from("truck"), nth),
        priority,
        cost,
        work: Work::Order(testing::commission(0, "truck")),
    }
}

// computer-players#unpaid-goal
#[test]
fn a_construct_goal_keeps_its_builder_while_it_saves_up() {
    let mut w = builder();
    w.set_stockpile(1, 100.0);
    earns(&mut w);
    let mut p = planner(vec![saves()]);
    let goal = |cost| Goal {
        cost,
        ..building_goal(vec![0], None)
    };
    let key = Key::Construct(0);
    let mut goals = vec![goal(250.0)];
    p.weigh(&w, &mut goals);
    assert_eq!(chooses(&mut p, &w, goals), []);
    assert_eq!(p.serving_of(0), Some(&key));
    // Its builder has had no orders on it, but it has the inertia.
    assert_eq!(p.fighting.had(0), None);
    assert!(p.carried_out(&key));
    // Once there's the money it's sent.
    w.set_stockpile(1, 250.0);
    assert!(builds(&chooses(&mut p, &w, vec![goal(250.0)])));
    assert_eq!(p.fighting.had(0), Some(&Told::Orders));
    // With more than it can count on to find, it lets its builder go.
    let mut p = planner(vec![saves()]);
    assert_eq!(chooses(&mut p, &w, vec![goal(1e6)]), []);
    assert_eq!(p.serving_of(0), None);
}

// computer-players#saving-for-goal
#[test]
fn it_pays_for_nothing_below_what_it_saves_for() {
    let mut w = base();
    w.set_stockpile(1, 250.0);
    let mut ego = saves();
    ego.goal_engine.build_queue_max_items = 5;
    let recruits = |w: &World, goals| chooses(&mut planner(vec![ego.clone()]), w, goals).len();
    let (dear, cheap) = (300.0, 50.0);
    // What's above it is paid for, and what's below it isn't.
    let above = vec![truck_goal(1, 500.0, cheap), truck_goal(2, 400.0, dear)];
    assert_eq!(recruits(&w, above), 1);
    let below = vec![truck_goal(1, 500.0, dear), truck_goal(2, 400.0, cheap)];
    assert_eq!(recruits(&w, below), 0);
    // One it can't afford even with its income is passed over.
    let beyond = vec![truck_goal(1, 500.0, 1e6), truck_goal(2, 400.0, cheap)];
    assert_eq!(recruits(&w, beyond), 1);
}

// computer-players#orders-by-goal
#[test]
fn goals_are_paid_for_by_what_they_come_out_worth() {
    let mut w = builder();
    w.set_stockpile(1, 250.0);
    earns(&mut w);
    let research = Goal {
        key: Key::Research(Id::from("radar")),
        priority: 400.0,
        cost: 200.0,
        work: Work::Orders(Vec::new()),
    };
    // Settled first, but worth less for how far its builder has to go.
    let mut build = building_goal(vec![0], None);
    build.priority = 500.0;
    build.cost = 200.0;
    if let Work::Sent { region, .. } = &mut build.work {
        *region = 1;
    }
    let travels = |max| {
        let mut ego = saves();
        ego.goal_engine.travel_time.max_travel_time = max;
        ego
    };
    let sent = |ego: Ego| {
        let goals = vec![build.clone(), research.clone()];
        builds(&chooses(&mut planner(vec![ego]), &w, goals))
    };
    assert!(sent(travels(1e6)));
    assert!(!sent(travels(0.1)));
}

// computer-players#cost-counted-twice
#[test]
fn a_goal_settled_again_has_its_cost_counted_again() {
    let mut w = contested();
    let kept = |w: &World| {
        // Wanting twice the strength there is, it comes to 500, below what's free.
        let (mut p, mut both) = wants_both(2000.0, w);
        let Work::Force { strength, .. } = &mut both.work else {
            unreachable!()
        };
        strength.target *= 2.0;
        strength.enough = strength.target;
        both.cost = 250.0;
        let key = both.key.clone();
        let free = Goal {
            key: Key::Research(Id::from("radar")),
            priority: 1500.0,
            cost: 0.0,
            work: Work::Orders(Vec::new()),
        };
        let mut goals = vec![both, free];
        p.weigh(w, &mut goals);
        chooses(&mut p, w, goals);
        p.carried_out(&key)
    };
    w.set_stockpile(1, 400.0);
    assert!(!kept(&w));
    w.set_stockpile(1, 500.0);
    assert!(kept(&w));
}

#[test]
fn its_recruits_fit_the_limits_together() {
    let mut w = base();
    w.set_stockpile(1, 1000.0);
    let mut ego = mood();
    asks_for(&mut ego, "oil", 250.0);
    ego.goal_engine.recruiting.specific_recruit_request[0].number_to_request = 2;
    ego.goal_engine.recruiting.max_goals_per_think = 2;
    ego.goal_engine.default_max_recruited_per_think = 2;
    ego.goal_engine.build_queue_max_items = 5;
    let trucks = |w: &World| {
        let orders = planner(vec![ego.clone()]).thought(w, 1);
        (orders.iter())
            .filter(|&o| *o == testing::commission(0, "truck"))
            .count()
    };
    assert_eq!(trucks(&w), 2);
    // Room for one more building, taken by either alone.
    let house = w.rules.economies.get_mut(&Id::from("house")).unwrap();
    house.production.set("building_limit_provided", 2.0);
    assert_eq!(trucks(&w), 1);
}

/// [`base`] whose HQ recruits companies of rated soldiers too, with room
/// for one company, which player 1 has, of soldiers worth less.
fn no_room_for_a_company() -> (World, usize) {
    let mut w = base();
    rate(&mut w, "soldier", 50.0);
    rate(&mut w, "conscript", 5.0);
    let company = testing::raised_company(&mut w, 1);
    testing::recruits(&mut w, "house", company, 1.0);
    let house = w.rules.economies.get_mut(&Id::from("house")).unwrap();
    house.production.set("unit_limit_provided", 1.0);
    let mut weak = testing::raised_company(&mut w, 1);
    for m in &mut weak.members {
        m.template = Id::from("conscript");
    }
    let r = w.add_organization(&weak);
    (w, r)
}

// computer-players#own-thing-lost
#[test]
fn it_neither_disbands_nor_recruits_once_another_goal_has_what_it_would_disband() {
    let (mut w, weak) = no_room_for_a_company();
    w.set_stockpile(1, 1000.0);
    rate(&mut w, "conscript", 50.0);
    let recruit = |priority| Goal {
        key: Key::Recruit(Id::from("company"), 1),
        priority,
        cost: 0.0,
        work: Work::Replace {
            organization: weak,
            recruit: testing::commission(0, "company"),
        },
    };
    let (key, defence) = (recruit(1.0).key, Key::Defend(0));
    let goes = |priority: f32| {
        let mut p = planner(vec![mood()]);
        p.serve(Member::Organization(weak), defence.clone());
        let mut goals = vec![recruit(priority), fight(0, false, 1000.0, &w)];
        p.weigh(&w, &mut goals);
        let orders = chooses(&mut p, &w, goals);
        assert!(p.carried_out(&key));
        let disbands = orders.contains(&Command::Disband { organization: weak });
        let recruits = orders.contains(&testing::commission(0, "company"));
        assert_eq!(disbands, recruits, "{orders:?}");
        (p.serving_of(weak).cloned(), recruits)
    };
    // The defence takes it from below, though not from above for less than
    // the recruit's priority.
    assert_eq!(goes(100.0), (Some(defence.clone()), false));
    assert_eq!(goes(5000.0), (Some(key.clone()), true));
}

#[test]
fn it_disbands_a_weaker_company_to_make_room_for_fighting_strength() {
    let (w, weak) = no_room_for_a_company();
    let orders = planner(vec![mood()]).thought(&w, 1);
    let disband = Command::Disband { organization: weak };
    assert!(orders.contains(&disband), "{orders:?}");
    assert!(
        orders.contains(&testing::commission(0, "company")),
        "{orders:?}"
    );
    // Not for one worth more than its share of the recruit.
    let mut ego = mood();
    ego.goal_engine.recruiting.replace_company_cv_mult = 0.05;
    let orders = planner(vec![ego]).thought(&w, 1);
    assert!(!orders.contains(&disband), "{orders:?}");
    assert!(
        !orders.contains(&testing::commission(0, "company")),
        "{orders:?}"
    );
}

/// Sets how much of `limit` a thing made from `template` uses.
fn uses(w: &mut World, template: &str, limit: &str, amount: f32) {
    let economy = w.rules.economies.entry(Id::from(template)).or_default();
    economy.upkeep.set(limit, amount);
}

// computer-players#max-goals-per-think
#[test]
fn a_limit_it_is_over_holds_back_only_what_uses_it() {
    let (mut w, _) = no_room_for_a_company();
    let company = w.rules.raisable[&Id::from("company")].clone();
    w.add_organization(&company);
    let limit = |w: &World, consumed: &str| {
        let limits = w.balance(1).limits;
        let limit = limits.into_iter().find(|l| l.consumed == *consumed);
        limit.map(|l| (l.used, l.provided)).unwrap()
    };
    assert_eq!(limit(&w, "unit_limit_consumed"), (2.0, 1.0));
    let mut ego = mood();
    asks_for(&mut ego, "oil", 250.0);
    let truck = testing::commission(0, "truck");
    let recruits = |w: &World| {
        let orders = planner(vec![ego.clone()]).thought(w, 1);
        orders.contains(&truck)
    };
    assert!(recruits(&w));
    // Not once the limit it does use is full.
    let used = limit(&w, "building_limit_consumed").0;
    let house = w.rules.economies.get_mut(&Id::from("house")).unwrap();
    house.production.set("building_limit_provided", used);
    assert!(!recruits(&w));
}

// computer-players#disbanding-to-make-room
#[test]
fn it_disbands_what_frees_as_much_as_the_recruit_needs() {
    let (mut w, weak) = no_room_for_a_company();
    let company = w.rules.raisable[&Id::from("company")].clone();
    w.add_organization(&company);
    let disbands = |w: &World| {
        let orders = planner(vec![mood()]).thought(w, 1);
        let disbands = orders.contains(&Command::Disband { organization: weak });
        let recruits = orders.contains(&testing::commission(0, "company"));
        assert_eq!(disbands, recruits, "{orders:?}");
        disbands
    };
    // Still over the limit once one has taken the other's place.
    assert_eq!(w.balance(1).limits[0].used, 2.0);
    assert!(disbands(&w));
    // With room for one of the two a recruit needs, what frees only one
    // won't do, though the recruit would fit.
    let light = Id::from("light");
    w.organizations[weak].template = light.clone();
    let economy = w.rules.economies[&Id::from("company")].clone();
    w.rules.economies.insert(light, economy);
    uses(&mut w, "company", "unit_limit_consumed", 2.0);
    let house = w.rules.economies.get_mut(&Id::from("house")).unwrap();
    house.production.set("unit_limit_provided", 4.0);
    assert_eq!(w.balance(1).limits[0].used, 3.0);
    assert!(!disbands(&w));
    uses(&mut w, "light", "unit_limit_consumed", 2.0);
    assert!(disbands(&w));
}

// computer-players#disbanding-to-make-room
#[test]
fn it_disbands_nothing_for_a_recruit_it_cant_pay_for_yet() {
    let (mut w, weak) = no_room_for_a_company();
    w.set_stockpile(1, 150.0);
    // It counts on enough to come for both.
    let house = w.rules.economies.get_mut(&Id::from("house")).unwrap();
    house.production.set("money", 10.0);
    let mut ego = saves();
    ego.goal_engine.build_queue_max_items = 5;
    let company = Goal {
        key: Key::Recruit(Id::from("company"), 1),
        priority: 400.0,
        cost: 100.0,
        work: Work::Replace {
            organization: weak,
            recruit: testing::commission(0, "company"),
        },
    };
    let disbands = |goals| {
        let mut p = planner(vec![ego.clone()]);
        let orders = chooses(&mut p, &w, goals);
        // It's held for the goal either way.
        assert_eq!(p.serving_of(weak), Some(&company.key));
        orders.contains(&Command::Disband { organization: weak })
    };
    assert!(disbands(vec![company.clone()]));
    // One above it takes the money.
    let research = Goal {
        key: Key::Research(Id::from("radar")),
        priority: 500.0,
        cost: 100.0,
        work: Work::Orders(Vec::new()),
    };
    assert!(!disbands(vec![research, company.clone()]));
}

/// A settlement of player 1's that recruits companies of rated pikemen,
/// with room for two.
fn village() -> World {
    let mut w = crate::companies::tests::village();
    rate(&mut w, "pikeman", 50.0);
    halves(&mut w);
    w
}

#[test]
fn it_recruits_the_companies_its_settlement_lists() {
    let w = village();
    let recruit = crate::companies::tests::recruit("company_pikeman");
    assert_eq!(planner(vec![mood()]).thought(&w, 1), [recruit]);
}

#[test]
fn it_disbands_a_weaker_company_for_one_its_settlement_has_no_room_for() {
    let mut w = village();
    rate(&mut w, "conscript", 5.0);
    let mut weak = w.rules.raisable[&Id::from("company_pikeman")].clone();
    for m in &mut weak.members {
        m.template = Id::from("conscript");
    }
    let first = w.add_organization(&weak);
    w.add_organization(&weak);
    let recruit = crate::companies::tests::recruit("company_pikeman");
    assert_eq!(w.check(1, &recruit), Err(crate::Refused::OverLimit));
    // Not for one worth more than its share of the recruit.
    let mut ego = mood();
    ego.goal_engine.recruiting.replace_company_cv_mult = 0.05;
    let orders = planner(vec![ego]).thought(&w, 1);
    let recruits = |o: &Command| matches!(o, Command::Disband { .. } | Command::Recruit { .. });
    assert!(!orders.iter().any(recruits), "{orders:?}");
    let mut orders = planner(vec![mood()]).thought(&w, 1);
    orders.retain(recruits);
    let disband = Command::Disband {
        organization: first,
    };
    assert_eq!(orders, [disband, recruit]);
    // Given in turn, the match takes both.
    for order in orders {
        w.apply(1, order).unwrap();
    }
}

#[test]
fn it_replaces_no_company_for_still_filling_up() {
    let mut w = village();
    let recruit = crate::companies::tests::recruit("company_pikeman");
    for _ in 0..2 {
        w.apply(1, recruit.clone()).unwrap();
    }
    // Each has only its captain, worth nothing, but will be as strong as
    // what would replace it.
    assert_eq!(w.current_value(0), 0.0);
    let orders = planner(vec![mood()]).thought(&w, 1);
    assert!(
        !(orders.iter()).any(|o| matches!(o, Command::Disband { .. } | Command::Recruit { .. })),
        "{orders:?}"
    );
}

#[test]
fn it_spares_a_company_whose_builders_are_still_to_come() {
    let mut w = village();
    rate(&mut w, "settler", 5.0);
    let mut settlers = w.rules.raisable[&Id::from("company_pikeman")].clone();
    for m in &mut settlers.members[..2] {
        m.template = Id::from("settler");
        let mut settler = testing::soldier(Vec::new());
        settler.builds = vec![Id::from("village")];
        m.fighter = Some(settler);
    }
    for _ in 0..2 {
        let r = w.add_organization(&settlers);
        for place in 0..2 {
            let u = w.organizations[r].units[place];
            w.units[u].awaited = true;
        }
        assert!(w.buildable(r).is_empty());
    }
    let orders = planner(vec![mood()]).thought(&w, 1);
    assert!(
        !(orders.iter()).any(|o| matches!(o, Command::Disband { .. })),
        "{orders:?}"
    );
}

#[test]
fn a_hero_makes_its_company_no_harder_to_replace() {
    let mut w = village();
    rate(&mut w, "conscript", 5.0);
    rate(&mut w, "andyr", 5000.0);
    w.rules.heroes = vec![data::Hero {
        id: "andyr".into(),
        random: true,
        group: None,
    }];
    let mut weak = w.rules.raisable[&Id::from("company_pikeman")].clone();
    for m in &mut weak.members {
        m.template = Id::from("conscript");
    }
    weak.members[2].template = Id::from("andyr");
    let led = w.add_organization(&weak);
    w.add_organization(&weak);
    let orders = planner(vec![mood()]).thought(&w, 1);
    assert!(
        orders.contains(&Command::Disband { organization: led }),
        "{orders:?}"
    );
}

#[test]
fn it_recruits_where_a_settlement_has_the_most_structures() {
    // `computer-players#recruiter-choice`
    let mut w = village();
    let far = testing::building_of("village", 51, 1, [60.0, 20.0]);
    let mill = |id, y| testing::building_of("mill", id, 1, [70.0, y]);
    w.add_buildings(&[far, mill(52, 20.0), mill(53, 30.0), mill(54, 40.0)]);
    // One still going up counts as much.
    w.buildings.last_mut().unwrap().constructing = true;
    let mut second = w.settlements[0].clone();
    (second.id, second.centre) = (61, 51);
    second.structures = vec![52, 53, 54];
    w.settlements.push(second);
    // Three at 50 each outweigh a random amount up to 100.
    for seed in 1..20 {
        let mut p = Planner::new(Arc::new(profile(vec![mood()])), seed, 0.0);
        let orders = p.thought(&w, 1);
        let at = orders.iter().find_map(|o| match o {
            Command::Recruit { settlement, .. } => Some(*settlement),
            _ => None,
        });
        assert_eq!(at, Some(1), "{orders:?}");
    }
}

/// [`base`] whose HQ recruits companies of rated engineers, who build
/// bunkers, with room for them.
fn engineers_offered() -> World {
    let mut w = base();
    rate(&mut w, "soldier", 50.0);
    let mut engineer = testing::soldier(Vec::new());
    engineer.builds = vec![Id::from("bunker")];
    let mut company = testing::raised_company(&mut w, 1);
    for m in &mut company.members {
        m.fighter = Some(engineer.clone());
    }
    testing::recruits(&mut w, "house", company, 1.0);
    let house = w.rules.economies.get_mut(&Id::from("house")).unwrap();
    house.production.set("unit_limit_provided", 5.0);
    let site = testing::building_of("bunker", 0, 0, [0.0, 0.0]);
    w.rules.buildable.insert(Id::from("bunker"), site);
    w
}

#[test]
fn it_recruits_a_builder_for_a_building_none_of_its_can_build() {
    let w = engineers_offered();
    let mut ego = mood();
    ego.goal_engine.recruiting.num_military_goals = 0;
    assert_eq!(planner(vec![ego.clone()]).thought(&w, 1), []);
    likes(&mut ego, "bunker", 100.0);
    let orders = planner(vec![ego]).thought(&w, 1);
    assert_eq!(orders, [testing::commission(0, "company")]);
}

/// Has bunkers require a brigade.
fn bunkers_need_a_brigade(w: &mut World) {
    let needs = data::Requires {
        structures: vec![vec![Id::from("brigade")]],
        ..Default::default()
    };
    w.rules.requires.insert(Id::from("bunker"), needs);
}

// computer-players#num-military-goals
#[test]
fn it_asks_for_no_builder_for_a_building_whose_requirements_arent_met() {
    let mut w = engineers_offered();
    bunkers_need_a_brigade(&mut w);
    let mut ego = likes_bunkers();
    ego.goal_engine.recruiting.num_military_goals = 0;
    assert_eq!(planner(vec![ego.clone()]).thought(&w, 1), []);
    w.add_buildings(&[testing::building_of("brigade", 20, 1, [35.0, 35.0])]);
    let orders = planner(vec![ego]).thought(&w, 1);
    assert_eq!(orders, [testing::commission(0, "company")]);
}

// computer-players#num-military-goals
#[test]
fn it_builds_only_buildings_whose_requirements_are_met() {
    let mut w = builder();
    bunkers_need_a_brigade(&mut w);
    // An enemy's brigade doesn't count.
    w.add_buildings(&[testing::building_of("brigade", 20, 2, [70.0, 70.0])]);
    let orders = planner(vec![likes_bunkers()]).thought(&w, 1);
    assert!(!builds(&orders), "{orders:?}");
    w.add_buildings(&[testing::building_of("brigade", 21, 1, [70.0, 10.0])]);
    let orders = planner(vec![likes_bunkers()]).thought(&w, 1);
    assert!(builds(&orders), "{orders:?}");
}

#[test]
fn a_request_asks_for_each_thing_it_matches() {
    let mut w = base();
    w.set_stockpile(1, 1000.0);
    let mut tanker = testing::truck();
    tanker.template = Id::from("tanker");
    w.rules.kinds.insert(Id::from("tanker"), kind(&["oil"]));
    let truck = w.rules.economies[&Id::from("truck")].clone();
    w.rules.economies.insert(Id::from("tanker"), truck);
    testing::recruits(&mut w, "house", tanker, 1.0);
    let mut ego = mood();
    asks_for(&mut ego, "oil", 250.0);
    ego.goal_engine.recruiting.max_goals_per_think = 2;
    ego.goal_engine.build_queue_max_items = 5;
    let mut orders = planner(vec![ego]).thought(&w, 1);
    orders.sort_by_key(|o| format!("{o:?}"));
    let both = [
        testing::commission(0, "tanker"),
        testing::commission(0, "truck"),
    ];
    assert_eq!(orders, both);
}

#[test]
fn it_plans_again_only_once_its_period_is_out() {
    let mut w = base();
    let mut ego = mood();
    asks_for(&mut ego, "oil", 250.0);
    ego.goal_engine.build_queue_max_items = 5;
    let mut p = planner(vec![ego]);
    assert_eq!(p.thought(&w, 1).len(), 1);
    w.time += 29.0;
    assert_eq!(p.thought(&w, 1), []);
    w.time += 1.0;
    assert_eq!(p.thought(&w, 1).len(), 1);
}

/// A mood filter on `resource`'s net amount a minute.
fn rate_filter(resource: &str, min: f32, max: f32) -> Filter {
    Filter {
        stat: Some(Id::from(format!("{resource}_rate"))),
        min,
        max,
        statistic: Some(Statistic::Rate(Id::from(resource))),
    }
}

/// A mood called `name` with `filter`.
fn filtered_by(name: &str, filter: Filter) -> Ego {
    let mut ego = mood();
    ego.ids = Some(Id::from(name));
    ego.filters.item.push(filter);
    ego
}

#[test]
fn a_mood_filter_tests_any_resource_rate() {
    let w = base();
    // The HQ nets 20 ammo a minute.
    let mut p = planner(vec![
        filtered_by("short", rate_filter("ammo", 0.0, 10.0)),
        filtered_by("stocked", rate_filter("ammo", 15.0, 30.0)),
    ]);
    p.thought(&w, 1);
    assert_eq!(p.mood(), Some(&Id::from("stocked")));
}

#[test]
fn a_rate_of_room_counts_no_more_than_there_can_be() {
    let mut w = base();
    let house = w.rules.economies.get_mut(&Id::from("house")).unwrap();
    house.production.set("unit_limit_provided", 6.0);
    let p = super::picture::Picture::new(&w, 1, &mut Vec::new());
    assert_eq!(p.rate("unit_limit_provided"), 6.0);
    w.rules.economy.limited_max = 1.0;
    let p = super::picture::Picture::new(&w, 1, &mut Vec::new());
    assert_eq!(p.rate("unit_limit_provided"), 1.0);
}

#[test]
fn a_mood_filter_tests_a_count() {
    let mut w = base();
    w.count(1, data::Count::SettlementsSurrendered, 2.0);
    let surrendered = |min: f32, max: f32| Filter {
        stat: Some(Id::from("SETTLEMENTS_SURRENDERED")),
        min,
        max,
        statistic: Some(Statistic::Count(data::Count::SettlementsSurrendered)),
    };
    let mut p = planner(vec![
        filtered_by("safe", surrendered(0.0, 1.0)),
        filtered_by("beaten", surrendered(2.0, 100.0)),
    ]);
    p.thought(&w, 1);
    assert_eq!(p.mood(), Some(&Id::from("beaten")));
}

#[test]
fn a_favourite_in_a_mood_filter_stands_at_minus_one() {
    let w = base();
    let favourite = |min: f32, max: f32| Filter {
        stat: Some(Id::from("FAVORITE_UNIT")),
        min,
        max,
        statistic: Some(Statistic::Favorite(data::Favorite::Unit)),
    };
    let mut p = planner(vec![
        filtered_by("none", favourite(0.0, 10.0)),
        filtered_by("minus", favourite(-1.0, -1.0)),
    ]);
    p.thought(&w, 1);
    assert_eq!(p.mood(), Some(&Id::from("minus")));
}

#[test]
fn it_posts_once_on_its_machine_that_no_mood_fits() {
    static POSTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let mut w = base();
    let never = || {
        vec![filtered_by(
            "never",
            rate_filter("money", f32::MAX, f32::MAX),
        )]
    };
    let mut turns = Turns::with_no_mood(&POSTED);
    let mut p = planner(never());
    p.think(&w, 1, &mut turns);
    assert_eq!(p.mood(), Some(&Id::from("never")));
    assert_eq!(
        turns.take_lines(),
        ["No ego matches game state for SAI profile (Test AI).  Message will not repeat."]
    );
    // Not again, for it or any other on the machine, in this match or the next.
    w.time += 60.0;
    p.think(&w, 1, &mut turns);
    planner(never()).think(&w, 2, &mut turns);
    let mut next = Turns::with_no_mood(&POSTED);
    planner(never()).think(&w, 1, &mut next);
    assert!(turns.take_lines().is_empty() && next.take_lines().is_empty());
}

#[test]
fn its_mood_changes_only_once_its_filters_fail() {
    let w = base();
    // The HQ nets 25 a minute.
    let filtered = |name: &str, min: f32, max: f32| {
        let mut ego = mood();
        ego.ids = Some(Id::from(name));
        ego.filters.item.push(rate_filter("money", min, max));
        ego
    };
    let mut p = planner(vec![
        filtered("poor", -100.0, 40.0),
        filtered("rich", 20.0, 100.0),
    ]);
    p.thought(&w, 1);
    assert_eq!(p.mood(), Some(&Id::from("poor")));
    let mut p = planner(vec![
        filtered("poor", -100.0, 10.0),
        filtered("rich", 20.0, 100.0),
    ]);
    p.thought(&w, 1);
    assert_eq!(p.mood(), Some(&Id::from("rich")));
}

#[test]
fn its_trucks_drive_off_to_unpack_away_from_the_enemy() {
    let mut w = base();
    let t = testing::numbered_truck(&mut w, 40, 1, [20.0, 40.0]);
    // Player 2's strength fills the right half.
    let mut enemy = testing::raised_company(&mut w, 2);
    enemy.id = 50;
    enemy.place([60.0, 40.0], [0.0, 1.0]);
    let e = w.add_organization(&enemy);
    rate(&mut w, "soldier", 50.0);
    assert!(w.full_value(e) > 0.0);
    let mut ego = mood();
    ego.goal_engine.unpacking.num_random_regions = 0;
    let orders = planner(vec![ego]).thought(&w, 1);
    let [
        Command::Unpack {
            organization, at, ..
        },
    ] = orders[..]
    else {
        panic!("not unpacked: {orders:?}");
    };
    assert_eq!(organization, t);
    assert_eq!(w.regions.at(at), Some(0));
}

// computer-players#unpack-region
#[test]
fn its_trucks_on_their_way_are_sent_to_the_spot_found_at_each_think() {
    let mut w = base();
    let t = testing::numbered_truck(&mut w, 40, 1, [20.0, 40.0]);
    let mut enemy = testing::raised_company(&mut w, 2);
    enemy.id = 50;
    enemy.place([60.0, 40.0], [0.0, 1.0]);
    w.add_organization(&enemy);
    rate(&mut w, "soldier", 50.0);
    let mut ego = mood();
    ego.goal_engine.unpacking.num_random_regions = 0;
    let sent_to = |w: &World| {
        let mut p = planner(vec![ego.clone()]);
        let orders = p.thought(w, 1);
        assert_eq!(p.served(Member::Organization(t)), Some(&Key::Unpack(t)));
        let [Command::Unpack { at, .. }] = orders[..] else {
            panic!("not sent to unpack: {orders:?}");
        };
        at
    };
    let found = sent_to(&w);
    assert_eq!(w.regions.at(found), Some(0));
    // Headed for another spot in the region, for the one found or into the
    // enemy's half, it's sent to the one found.
    for headed in [[22.0, 40.0], found, [60.0, 40.0]] {
        w.organizations[t].task.unpack_at = Some((headed, [0.0, 1.0]));
        assert_eq!(sent_to(&w), found);
    }
    assert_ne!(found, [22.0, 40.0]);
}

#[test]
fn a_regiment_that_lost_its_truck_isnt_sent_to_unpack() {
    let mut w = base();
    let mut hq = testing::raised_company(&mut w, 1);
    hq.id = 50;
    hq.unpacks = testing::truck().unpacks;
    hq.primary = Some(0);
    hq.place([20.0, 40.0], [0.0, 1.0]);
    let r = w.add_organization(&hq);
    let unpacks = |w: &World| {
        let orders = planner(vec![mood()]).thought(w, 1);
        let to_unpack =
            |o: &Command| matches!(*o, Command::Unpack { organization, .. } if organization == r);
        orders.iter().any(to_unpack)
    };
    assert!(unpacks(&w));
    let truck = w.organizations[r].units[0];
    w.units[truck].die(0.0);
    assert!(w.survivors(r).next().is_some());
    assert!(!unpacks(&w));
}

#[test]
fn its_trucks_unpack_only_out_of_enemy_guard_zones() {
    let mut w = base();
    testing::numbered_truck(&mut w, 40, 1, [20.0, 40.0]);
    let mut enemy = testing::raised_company(&mut w, 2);
    enemy.id = 50;
    enemy.place([60.0, 40.0], [0.0, 1.0]);
    let e = w.add_organization(&enemy);
    let mut ego = mood();
    ego.goal_engine.unpacking.num_random_regions = 0;
    let unpacks = |w: &World| {
        let orders = planner(vec![ego.clone()]).thought(w, 1);
        (orders.iter()).any(|o| matches!(o, Command::Unpack { .. }))
    };
    assert!(unpacks(&w));
    // The enemy's guard zone over the whole map leaves it nowhere.
    let template = w.units[w.organizations[e].units[0]].template.clone();
    w.rules.guard_zones.insert(template, 1000.0);
    assert!(!unpacks(&w));
}

#[test]
fn it_researches_what_its_mood_rates() {
    let mut w = base();
    let research = |id: &str| data::Research {
        technology: Id::from(id),
        grant: data::Grant::Side,
        seconds: 1.0,
        cost: testing::amounts(&[("money", 50.0)]),
        structures: Vec::new(),
        structures_any: false,
        properties: Vec::new(),
        properties_any: false,
    };
    w.rules.research_lists.insert(
        Id::from("house"),
        vec![research("tech_slow"), research("tech_fast")],
    );
    let mut ego = mood();
    ego.goal_engine.research.base_priority = 10.0;
    ego.goal_engine.research.tech_priority.push(TechPriority {
        tech: Some(Id::from("tech_fast")),
        priority: 50.0,
    });
    let orders = planner(vec![ego]).thought(&w, 1);
    assert_eq!(
        orders,
        [Command::Research {
            building: 0,
            technology: Id::from("tech_fast"),
        }]
    );
}

#[test]
fn it_attacks_an_enemy_it_knows_of() {
    let mut w = testing::skirmish();
    rated_halves(&mut w);
    // It's worth attacking only for what the mood makes of it.
    let mut ego = mood();
    likes(&mut ego, "squad", 500.0);
    ego.goal_engine.offensive_cv.min_cv_to_assign = 1.0;
    let orders = planner(vec![ego]).thought(&w, 1);
    // It's sent onto the regiment it sees, to attack it.
    assert!(
        orders.contains(&Command::MoveOnto {
            organization: 0,
            piece: crate::Piece::Organization(1),
        }),
        "{orders:?}"
    );
}

/// A lone unit of player 1's that liked an enemy's house in sight, and has
/// since been moved out of sight of it, with its planner and the one region's
/// centre. The house can be packed up if it `packs`.
fn house_out_of_sight(packs: bool) -> (World, Planner, [f32; 2]) {
    let house = testing::building(50, 2, [10.0, 30.0]);
    let mut w = testing::with_buildings(testing::skirmish(), &[house]);
    if packs {
        w.rules.packing.insert(Id::from("house"), testing::packs());
    }
    w.units[1].died = Some(0.0);
    rated_halves(&mut w);
    let sight = data::Sight {
        range: 15.0,
        remote: 0.0,
    };
    w.rules.sights.insert(Id::from("squad"), sight);
    w.set_fog(data::FogSetting::Explored);
    let mut ego = mood();
    likes(&mut ego, "house", 500.0);
    ego.goal_engine.offensive_cv.min_cv_to_assign = 1.0;
    let mut p = planner(vec![ego]);
    let place = |w: &mut World, at: [f32; 2]| {
        w.units[0].position = at;
        testing::put_organization(w, 0, at);
        w.tick();
    };
    place(&mut w, [15.0, 25.0]);
    assert!(p.thought(&w, 1).contains(&ONTO_HOUSE));
    let far = w.pathing.size() - 5.0;
    place(&mut w, [far, far]);
    w.time += 60.0;
    assert!(!w.sees_building(1, 0));
    let centre = w.regions.regions[0].centre;
    (w, p, centre)
}

const ONTO_HOUSE: Command = Command::MoveOnto {
    organization: 0,
    piece: Piece::Building(0),
};

/// Whether `orders` send the first organization anywhere.
fn goes(orders: &[Command]) -> bool {
    (orders.iter()).any(|o| matches!(o, Command::Move { .. } | Command::MoveOnto { .. }))
}

// computer-players#region-attack-remembered
#[test]
fn it_goes_onto_a_building_it_only_remembers_as_it_really_is() {
    let (w, p, _) = house_out_of_sight(false);
    let orders = |w: &World| {
        let mut p = planner(p.moods().to_vec());
        p.thought(w, 1)
    };
    assert!(orders(&w).contains(&ONTO_HOUSE));
    // What it's become since is what counts.
    let mut other = w.clone();
    other.buildings[0].template = Id::from("shed");
    other.buildings[0].fighter.destructible = false;
    assert!(!goes(&orders(&other)), "can't be destroyed");
    let mut gone = w.clone();
    gone.buildings[0].state = crate::State::Destroyed(w.time);
    assert!(!goes(&orders(&gone)), "destroyed");
}

// computer-players#region-attack-remembered
#[test]
fn it_goes_to_the_regions_centre_for_a_building_that_may_have_packed_up() {
    let (mut w, mut p, centre) = house_out_of_sight(true);
    let to_centre = Command::Move {
        organization: 0,
        to: centre,
        facing: None,
    };
    assert!(p.thought(&w, 1).contains(&to_centre));
    let fresh = |w: &World| planner(p.moods().to_vec()).thought(w, 1);
    // It goes by the picture, whatever's become of the building.
    for state in [
        crate::State::Destroyed(w.time),
        crate::State::Packed(w.time, 1),
    ] {
        w.buildings[0].state = state;
        assert!(fresh(&w).contains(&to_centre), "{state:?}");
    }
    w.buildings[0].owner = 1;
    w.buildings[0].template = Id::from("shed");
    w.buildings[0].state = crate::State::Destroyed(w.time);
    w.buildings[0].pictured.get_mut(&1).unwrap().owner = 1;
    assert!(!goes(&fresh(&w)), "remembered as its own");
}

// computer-players#region-attack-remembered
// computer-players#own-flares
#[test]
fn a_building_it_has_only_a_picture_of_is_worth_what_was_pictured() {
    let (mut w, p, _) = house_out_of_sight(true);
    let worth = |w: &World| {
        let picture = super::picture::Picture::new(w, 1, &mut Vec::new());
        let aims = super::fighting::aims(p.ego(), &picture);
        aims.iter().map(|a| a.worth).collect::<Vec<_>>()
    };
    let standing = worth(&w);
    assert!(matches!(standing[..], [w] if w >= 500.0), "{standing:?}");
    w.buildings[0].template = Id::from("shed");
    w.buildings[0].state = crate::State::Destroyed(w.time);
    assert_eq!(worth(&w), standing);
    // Seen again, it's forgotten.
    w.buildings[0].pictured.clear();
    assert_eq!(worth(&w), []);
}

#[test]
fn a_mood_weighs_its_goals() {
    let mut w = testing::skirmish();
    rated_halves(&mut w);
    let mut ego = mood();
    likes(&mut ego, "squad", 500.0);
    ego.goal_engine.offensive_cv.min_cv_to_assign = 1.0;
    // Attacking is ruled out, and defending pays nothing.
    for goal in ["ATTACK_REGION", "DEFEND_REGION"] {
        ego.goal_engine.goal_priority.push(GoalPriority {
            goal_ids: Some(Id::from(goal)),
            multiplier: 0.0,
            ..Default::default()
        });
    }
    assert_eq!(planner(vec![ego]).thought(&w, 1), []);
}

#[test]
fn a_fight_is_worth_more_with_the_strength_it_wants() {
    let wanted = Wanted {
        target: 100.0,
        enough: 250.0,
        exponent: 2.0,
        over: 4.0,
        given: 0.0,
        allied: 0.0,
    };
    assert_eq!(wanted.factor(50.0, 1.0), 0.25);
    assert_eq!(wanted.factor(100.0, 1.0), 1.0);
    assert_eq!(wanted.factor(175.0, 1.0), 2.5);
    assert_eq!(wanted.factor(1000.0, 1.0), 4.0);
    let helped = Wanted {
        given: 50.0,
        ..wanted
    };
    assert_eq!(helped.factor(50.0, 1.0), 1.0);
}

#[test]
fn allies_strength_adds_to_a_fights_worth_but_never_fills_it() {
    let wanted = Wanted {
        target: 100.0,
        enough: 250.0,
        exponent: 2.0,
        over: 4.0,
        given: 0.0,
        allied: 100.0,
    };
    assert_eq!(wanted.factor(0.0, 1.0), 1.0);
    assert_eq!(wanted.factor(100.0, 1.0), 3.0);
    assert_eq!(wanted.factor(200.0, 1.0), 4.0);
    assert!(wanted.short(99.0) && !wanted.short(100.0));
    // Allies alone with enough: its own units add nothing, yet it still
    // wants them.
    let crowded = Wanted {
        allied: 400.0,
        ..wanted
    };
    assert_eq!(crowded.factor(0.0, 1.0), crowded.factor(200.0, 1.0));
    assert!(crowded.short(0.0));
    // Its own buildings do fill it.
    let held = Wanted {
        given: 100.0,
        ..wanted
    };
    assert!(!held.short(0.0));
}

#[test]
fn it_gives_no_orders_while_triggers_have_switched_it_off() {
    let mut w = base();
    let mut ego = mood();
    asks_for(&mut ego, "oil", 250.0);
    let mut p = planner(vec![ego]);
    w.triggers.computer.off_for_sides.insert(1);
    assert_eq!(p.thought(&w, 1), []);
    // Back on, it plans at once.
    w.triggers.computer.off_for_sides.remove(&1);
    assert_eq!(p.thought(&w, 1), [testing::commission(0, "truck")]);
}

#[test]
fn a_truck_answers_requests_by_its_own_properties_alone() {
    let mut w = base();
    // Its depot makes oil, but the truck itself is only a truck.
    w.rules.kinds.insert(Id::from("truck"), kind(&["truck"]));
    w.rules.kinds.insert(Id::from("depot"), kind(&["oil"]));
    let mut ego = mood();
    asks_for(&mut ego, "oil", 250.0);
    assert_eq!(planner(vec![ego]).thought(&w, 1), []);
}

#[test]
fn a_thing_takes_the_best_of_the_entries_it_matches_not_their_sum() {
    let mut w = base();
    w.rules
        .kinds
        .insert(Id::from("truck"), kind(&["oil", "ammo"]));
    let mut ego = mood();
    asks_for(&mut ego, "oil", 250.0);
    // Liked as ammo less than it's disliked as nothing else.
    ego.goal_engine.actor_priority.push(ActorPriority {
        property_ids: Some(Id::from("ammo")),
        value: 100.0,
        ..Default::default()
    });
    likes(&mut ego, "truck", -1000.0);
    // 250, not 250 + 100 - 1000.
    assert_eq!(
        planner(vec![ego]).thought(&w, 1),
        [testing::commission(0, "truck")]
    );
}

#[test]
fn a_hurt_unit_out_of_supply_runs_back_into_it() {
    let w = hurt(0.1);
    let c = 1;
    assert!(!w.supplied(1, w.centre(c)) && w.supplied(1, [20.0, 25.0]));
    let orders = planner(vec![mood()]).thought(&w, 1);
    let ran = orders.iter().find_map(|o| match *o {
        Command::Run {
            organization, to, ..
        } if organization == c => Some(to),
        _ => None,
    });
    let to = ran.unwrap_or_else(|| panic!("didn't run: {orders:?}"));
    assert!(w.supplied(1, to));
    // Within reach of the house that gives it.
    assert!(crate::distance(to, w.buildings[0].position) <= 0.9 * 30.0);
}

/// A fight in `region` of player 1's with `priority`, wanting next to no
/// strength.
fn fight(region: usize, attack: bool, priority: f32, w: &World) -> super::planner::Goal {
    use super::planner::{Goal, Key, Work};
    Goal {
        key: match attack {
            true => Key::Attack(region),
            false => Key::Defend(region),
        },
        priority,
        cost: 0.0,
        work: Work::Force {
            region,
            to: w.regions.regions[region].centre,
            attack,
            walled: false,
            approach: super::planner::Approach::Move,
            strength: Wanted {
                target: 1.0,
                enough: 1.0,
                exponent: 1.0,
                over: 1.0,
                given: 0.0,
                allied: 0.0,
            },
        },
    }
}

/// The goal each of player 1's units serves once `p` has shared them out
/// among `goals`.
fn shared_out(
    p: &Planner,
    w: &World,
    goals: Vec<super::planner::Goal>,
) -> std::collections::HashMap<Member, super::planner::Key> {
    let mut memory = Vec::new();
    let picture = super::picture::Picture::new(w, 1, &mut memory);
    super::choosing::choose(p, &picture, goals).serving
}

/// Two riflemen of player 1's at `places`, as shares of the map's side,
/// and what a fight worth 1000 at its middle comes to with those of them
/// in `set` on it, wherever they come from.
fn fight_worth(
    ego: &Ego,
    w: &mut World,
    places: [[f32; 2]; 2],
    attack: bool,
    set: &[usize],
) -> f32 {
    let side = w.pathing.size();
    for (r, [x, y]) in places.into_iter().enumerate() {
        let at = [x * side, y * side];
        let u = w.organizations[r].units[0];
        w.units[u].position = at;
        w.organizations[r].position = at;
    }
    let mut ego = ego.clone();
    ego.goal_engine.travel_time.travel_time_exponent = 0.0;
    Arc::make_mut(&mut w.regions).regions[0].centre = [side / 2.0, side / 2.0];
    let goal = fight(0, attack, 1000.0, w);
    let p = planner(vec![ego]);
    let mut memory = Vec::new();
    let picture = super::picture::Picture::new(w, 1, &mut memory);
    let set: Vec<Member> = set.iter().map(|&r| Member::Organization(r)).collect();
    super::choosing::worth_with(&p, &picture, vec![goal], 0, &set)
}

fn two_riflemen() -> World {
    let fighters = (0..2)
        .map(|_| testing::soldier(vec![testing::rifle(12.0, 10.0)]))
        .collect();
    let mut w = testing::battle(&[1, 1], fighters, testing::at_war());
    rated_halves(&mut w);
    w
}

#[test]
fn an_attack_is_worth_less_the_more_sides_its_units_come_from() {
    let mut w = two_riflemen();
    let ego = mood();
    let (east, north, west, on) = ([0.8, 0.5], [0.5, 0.2], [0.2, 0.5], [0.5, 0.5]);
    let mut worth = |places, attack, set: &[usize]| fight_worth(&ego, &mut w, places, attack, set);
    let near = |a: f32, b: f32| (a - b).abs() < 0.05;
    assert!(near(worth([east, north], true, &[0]), 1000.0));
    assert!(near(worth([east, east], true, &[0, 1]), 1000.0));
    assert!(near(worth([east, north], true, &[0, 1]), 741.4));
    // One standing on the target counts, coming from nowhere.
    assert!(near(worth([east, on], true, &[0, 1]), 650.0));
    assert!(near(worth([east, west], true, &[0, 1]), 600.0));
    assert!(near(worth([on, west], true, &[0]), 600.0));
    // A defence is as good from every side.
    assert!(near(worth([east, west], false, &[0, 1]), 1000.0));
}

// computer-players#mixed-forces
#[test]
fn a_goals_own_strength_counts_for_more_the_more_mixed_its_units_are() {
    let element = |property: &str, max_percent| data::sai::MixElement {
        property: Some(property.into()),
        max_percent,
        max_multiplier: 1.25,
    };
    let mut ego = mood();
    let combat = &mut ego.goal_engine.combat;
    combat.combined_arms_general = data::sai::CombinedArms {
        base_multiplier: 0.8,
        element: vec![element("melee", 0.4), element("ranged", 0.4)],
    };
    combat.combined_arms_walls = combat.combined_arms_general.clone();
    (combat.combined_arms_walls.element).push(element("siege", 0.2));
    ego.goal_engine.travel_time.travel_time_exponent = 0.0;
    // `melee` of the strength is a swordsman's and the rest an archer's, or
    // a catapult's.
    let factor = |melee: f32, other: &str, walled: bool, allied: f32, set: &[usize]| {
        let mut w = two_riflemen();
        for (r, name) in ["sword", other].into_iter().enumerate() {
            let u = w.organizations[r].units[0];
            w.units[u].template = name.into();
            rate(&mut w, name, 50.0);
        }
        for (name, property) in [("sword", "melee"), ("bow", "ranged"), ("catapult", "siege")] {
            w.rules.kinds.insert(name.into(), kind(&[property]));
        }
        let most = w.current_value(0);
        for (r, share) in [melee, 1.0 - melee].into_iter().enumerate() {
            let u = w.organizations[r].units[0];
            w.units[u].health *= share.max(1e-6);
        }
        // All from one side.
        let far = [w.pathing.size() * 50.0, w.units[0].position[1]];
        Arc::make_mut(&mut w.regions).regions[0].centre = far;
        let mut goal = fight(0, walled, 1.0, &w);
        let Work::Force {
            strength,
            walled: at_walls,
            ..
        } = &mut goal.work
        else {
            unreachable!()
        };
        *at_walls = walled;
        *strength = Wanted {
            target: 100.0 * most,
            enough: 200.0 * most,
            exponent: 1.0,
            over: 1.0,
            given: 0.0,
            allied: allied * most,
        };
        let p = planner(vec![ego.clone()]);
        let mut memory = Vec::new();
        let picture = super::picture::Picture::new(&w, 1, &mut memory);
        let set: Vec<Member> = set.iter().map(|&r| Member::Organization(r)).collect();
        let worth = super::choosing::worth_with(&p, &picture, vec![goal], 0, &set);
        (worth * 100_000.0).round() / 1000.0
    };
    let both = &[0, 1];
    assert_eq!(factor(0.5, "bow", false, 0.0, both), 1.25);
    assert_eq!(factor(1.0, "bow", false, 0.0, &[0]), 1.0);
    assert_eq!(factor(0.8, "bow", false, 0.0, both), 1.125);
    // Its allies' strength isn't multiplied.
    assert_eq!(factor(0.5, "bow", false, 1.0, both), 2.25);
    // Siege units count for more only at walls.
    assert_eq!(factor(0.8, "catapult", false, 0.0, both), 1.0);
    assert_eq!(factor(0.8, "catapult", true, 0.0, both), 1.25);
}

#[test]
fn an_attack_is_worth_more_to_a_side_with_no_source_of_supply() {
    let mut w = two_riflemen();
    let mut ego = mood();
    ego.goal_engine.offensive_cv.no_primary_supply_bonus = 500.0;
    let places = [[0.8, 0.5], [0.2, 0.5]];
    let worth = |w: &mut World, attack, set: &[usize]| fight_worth(&ego, w, places, attack, set);
    // After its units' directions are weighed, and with no units at all,
    // which count as a strength of 0.01 coming from every side.
    assert_eq!(worth(&mut w, true, &[0]), 1500.0);
    assert_eq!(worth(&mut w, true, &[0, 1]), 1100.0);
    assert_eq!(worth(&mut w, true, &[]), 506.0);
    assert_eq!(worth(&mut w, false, &[0]), 1000.0);
    assert_eq!(worth(&mut w, false, &[]), 10.0);
    // A relay is no source.
    w.add_buildings(&[testing::building(9, 1, [10.0, 10.0])]);
    let supply = |relay| data::Supply {
        range: 20.0,
        relay,
        stockpile_max: 0.0,
    };
    (w.rules.supplies).insert(Id::from("house"), supply(true));
    assert_eq!(worth(&mut w, true, &[0]), 1500.0);
    (w.rules.supplies).insert(Id::from("house"), supply(false));
    assert_eq!(worth(&mut w, true, &[0]), 1000.0);
    assert_eq!(worth(&mut w, true, &[]), 6.0);
    // Disabled, it's a source still.
    w.buildings[0].state = crate::State::Disabled;
    assert_eq!(worth(&mut w, true, &[0]), 1000.0);
}

#[test]
fn with_no_supply_a_unit_far_from_an_attack_under_strength_is_kept_off_it() {
    use super::planner::{Key, Work};
    let mut w = two_riflemen();
    let side = w.pathing.size();
    for r in 0..2 {
        let u = w.organizations[r].units[0];
        w.units[u].position = [side * 0.1, side / 2.0];
        w.organizations[r].position = [side * 0.1, side / 2.0];
    }
    let serving = |bonus: f32| {
        let mut ego = mood();
        ego.goal_engine.offensive_cv.no_primary_supply_bonus = bonus;
        let mut attack = fight(1, true, 1000.0, &w);
        if let Work::Force { strength, .. } = &mut attack.work {
            strength.target = 1000.0;
            strength.enough = 1000.0;
        }
        shared_out(&planner(vec![ego]), &w, vec![attack])
    };
    assert_eq!(
        serving(0.0).get(&Member::Organization(0)),
        Some(&Key::Attack(1))
    );
    // The attack holds the bonus with nobody on it, and less of it with
    // a unit that has far to come.
    assert_eq!(serving(500.0).get(&Member::Organization(0)), None);
}

#[test]
fn a_goal_takes_a_unit_from_one_ranked_above_that_gains_less_from_it() {
    use super::planner::Key;
    let mut w = testing::skirmish();
    rated_halves(&mut w);
    let mut ego = mood();
    // Its rifleman is next to no use defending.
    ego.goal_engine.goal_priority.push(GoalPriority {
        goal_ids: Some(Id::from("DEFEND_REGION")),
        actor_preference: vec![data::sai::ActorPreference {
            actor_ids: Some(Id::from("squad")),
            multiplier: 0.01,
            ..Default::default()
        }],
        ..Default::default()
    });
    let p = planner(vec![ego]);
    let serving = shared_out(
        &p,
        &w,
        vec![fight(0, false, 1000.0, &w), fight(1, true, 900.0, &w)],
    );
    assert_eq!(serving.get(&Member::Organization(0)), Some(&Key::Attack(1)));
}

#[test]
fn a_goals_preferences_count_as_their_entries_say() {
    use data::sai::ActorPreference;
    let w = testing::skirmish();
    let mut ego = mood();
    let soldier = || Some(Id::from("soldier"));
    ego.goal_engine.goal_priority.push(GoalPriority {
        goal_ids: Some(Id::from("ATTACK_REGION")),
        actor_preference: vec![
            // Once per matching company.
            ActorPreference {
                actor_ids: soldier(),
                value: 7.0,
                ..Default::default()
            },
            // Once for each matching member.
            ActorPreference {
                actor_ids: soldier(),
                value: 10.0,
                count_value_once_per_company: false,
                ..Default::default()
            },
            // Once for the whole goal.
            ActorPreference {
                actor_ids: soldier(),
                multiplier: 2.0,
                ..Default::default()
            },
            // Once for each matching company.
            ActorPreference {
                actor_ids: soldier(),
                multiplier: 3.0,
                count_multiplier_once_per_goal: false,
                ..Default::default()
            },
            // Once for each matching company and member.
            ActorPreference {
                actor_ids: soldier(),
                multiplier: 5.0,
                count_multiplier_once_per_goal: false,
                count_multiplier_once_per_company: false,
                ..Default::default()
            },
            // Matching nothing.
            ActorPreference {
                actor_ids: Some(Id::from("tank")),
                value: 1000.0,
                multiplier: 0.0,
                ..Default::default()
            },
        ],
        ..Default::default()
    });
    let each = |r| super::liking::preference(&ego, &w, "ATTACK_REGION", r);
    let (one, two) = (each(0), each(1));
    assert_eq!((one.value, one.multiplier, one.once), (17.0, 15.0, 0b111));
    // Both companies on the goal still multiply its once-per-goal entry
    // by 2 only once.
    let weights = ego.goal_engine.weights("ATTACK_REGION");
    let once = super::liking::goal_multiplier(weights, one.once | two.once);
    assert_eq!(once, 2.0);
}

// computer-players#attack-commit-distance
#[test]
fn a_unit_stays_on_its_attack_when_one_nearby_is_ranked_higher() {
    use super::planner::Key;
    let mut w = testing::skirmish();
    rated_halves(&mut w);
    let goes = |ordered: bool, commit: u32, linked: u32| {
        let mut ego = mood();
        ego.goal_engine.combat.attack_commit_distance = commit;
        ego.goal_engine.combat.linked_region_distance = linked;
        let mut p = planner(vec![ego]);
        p.serve(Member::Organization(0), Key::Attack(1));
        if ordered {
            p.fighting.told([(0, Told::Orders)].into());
        }
        let goals = vec![fight(0, true, 1000.0, &w), fight(1, true, 500.0, &w)];
        shared_out(&p, &w, goals)
            .get(&Member::Organization(0))
            .cloned()
    };
    // It's locked on to its own once that has given it orders, while near.
    assert_eq!(goes(true, 3, 0), Some(Key::Attack(1)));
    assert_eq!(goes(false, 3, 0), Some(Key::Attack(0)));
    assert_eq!(goes(true, 0, 0), Some(Key::Attack(0)));
    // Not locked, it still stays while the higher shares its strength.
    assert_eq!(goes(true, 0, 2), Some(Key::Attack(1)));
}

/// [`crate::airfields::tests::field`], cut into halves, with player 2's
/// house at 80,50 worth attacking and at `health` of its 100.
fn airfield(health: f32) -> World {
    let mut w = crate::airfields::tests::field();
    halves(&mut w);
    w.buildings[2].health = health;
    w
}

/// A mood that likes attacking houses.
fn likes_houses() -> Ego {
    let mut ego = mood();
    likes(&mut ego, "house", 500.0);
    ego
}

fn air_attacks(orders: &[Command]) -> Vec<&Command> {
    (orders.iter())
        .filter(|c| matches!(c, Command::AirAttack { .. }))
        .collect()
}

#[test]
fn it_air_attacks_a_damaged_target_with_its_escort_on() {
    use crate::Piece;
    use crate::airfields::tests::BASE;
    // Whole, alone and in no region it attacks, the house isn't worth it.
    let w = airfield(100.0);
    assert!(air_attacks(&planner(vec![likes_houses()]).thought(&w, 1)).is_empty());
    let w = airfield(60.0);
    let mut p = planner(vec![likes_houses()]);
    let orders = p.thought(&w, 1);
    let escort = Command::Escort {
        base: BASE,
        on: true,
    };
    let strike = Command::AirAttack {
        base: BASE,
        at: [80.0, 50.0],
        on: Some(Piece::Building(2)),
    };
    let at = |c: &Command| orders.iter().position(|o| o == c);
    assert!(at(&escort).unwrap() < at(&strike).unwrap(), "{orders:?}");
}

#[test]
fn it_air_attacks_an_enemy_in_the_air() {
    use crate::Piece;
    let mut w = airfield(100.0);
    let truck = testing::owned_truck(&mut w, 2, [80.0, 70.0]);
    for u in w.survivors(truck).collect::<Vec<_>>() {
        w.units[u].aloft = true;
    }
    let mut ego = mood();
    likes(&mut ego, "truck", 500.0);
    ego.goal_engine.combat.air_attacks.no_bonus_penalty = 1.0;
    let orders = planner(vec![ego]).thought(&w, 1);
    let on: Vec<_> = (air_attacks(&orders).into_iter())
        .map(|c| match c {
            Command::AirAttack { on, .. } => *on,
            _ => unreachable!(),
        })
        .collect();
    assert!(on.contains(&Some(Piece::Organization(truck))), "{orders:?}");
}

// computer-players#air-attack-priority
#[test]
fn it_air_attacks_no_regiment_in_supply() {
    let struck = |uses: Option<bool>, in_supply: bool, health: f32| {
        let mut w = airfield(100.0);
        let truck = testing::owned_truck(&mut w, 2, [80.0, 70.0]);
        if let Some(supply_used) = uses {
            let logistics = data::Logistics {
                supply_used,
                ..testing::logistics(None)
            };
            (w.rules.logistics).insert(w.organizations[truck].template.clone(), logistics);
        }
        w.organizations[truck].in_supply = in_supply;
        for u in w.survivors(truck).collect::<Vec<_>>() {
            w.units[u].health = health * w.max_health(u);
        }
        let mut ego = mood();
        likes(&mut ego, "truck", 500.0);
        ego.goal_engine.combat.air_attacks.no_bonus_penalty = 1.0;
        ego.goal_engine.combat.air_attacks.resupplying_mult = 0.0;
        let orders = planner(vec![ego]).thought(&w, 1);
        let on = Some(Piece::Organization(truck));
        (orders.iter()).any(|c| matches!(c, Command::AirAttack { on: o, .. } if *o == on))
    };
    for health in [1.0, 0.6] {
        assert!(!struck(Some(true), true, health), "in supply at {health}");
        assert!(struck(Some(true), false, health), "out of it at {health}");
        // One that uses none, and a lone unit, are struck anywhere.
        assert!(struck(Some(false), true, health), "using none at {health}");
        assert!(struck(None, true, health), "alone at {health}");
    }
}

/// Has player 1's side remember the building at `b`, out of its sight.
fn remembers(w: &mut World, b: usize) {
    w.set_fog(data::FogSetting::Explored);
    let picture = crate::Picture {
        time: w.time,
        template: w.buildings[b].template.clone(),
        owner: w.buildings[b].owner,
        health: w.building_max_health(b),
        max_health: w.building_max_health(b),
    };
    w.buildings[b].pictured.insert(1, picture);
    assert!(!w.sees_building(1, b));
}

// computer-players#air-attack-priority
#[test]
fn it_air_attacks_a_remembered_target_by_its_true_state() {
    let strikes = |health: f32, shooting: bool| {
        let mut w = airfield(health);
        remembers(&mut w, 2);
        let truck = testing::owned_truck(&mut w, 1, [20.0, 90.0]);
        let unit = w.organizations[truck].units[0];
        w.buildings[2].target = shooting.then_some(crate::Target::Unit(unit));
        let orders = planner(vec![likes_houses()]).thought(&w, 1);
        !air_attacks(&orders).is_empty()
    };
    assert!(!strikes(100.0, false));
    assert!(strikes(60.0, false), "damaged");
    assert!(strikes(100.0, true), "fighting");
}

#[test]
fn a_carriers_bomber_air_attacks_too() {
    use crate::{Piece, Target};
    let (mut w, carrier) = crate::airfields::tests::fleet();
    halves(&mut w);
    w.buildings[2].health = 60.0;
    // The airfield has no bombers left.
    for berth in &mut w.buildings[1].airbase.hangar[..2] {
        berth.health = 0.0;
    }
    let strike = Command::AirAttack {
        base: Target::Unit(carrier),
        at: [80.0, 50.0],
        on: Some(Piece::Building(2)),
    };
    let orders = planner(vec![likes_houses()]).thought(&w, 1);
    assert_eq!(air_attacks(&orders), [&strike], "{orders:?}");
}

#[test]
fn it_waits_before_air_attacking_the_same_target_again() {
    let mut w = airfield(60.0);
    let mut p = planner(vec![likes_houses()]);
    // Both its bombers are on the one target.
    assert_eq!(air_attacks(&p.thought(&w, 1)).len(), 2);
    // Nothing went, but it plans again before 120 seconds are out.
    w.time += 90.0;
    assert!(air_attacks(&p.thought(&w, 1)).is_empty());
    w.time += 30.0;
    assert_eq!(air_attacks(&p.thought(&w, 1)).len(), 2);
}

#[test]
fn a_side_whose_game_has_no_air_attacks_sends_none() {
    let w = airfield(60.0);
    let profile = Profile {
        sends_air_attacks: false,
        stops_when_lost: false,
        ..profile(vec![likes_houses()])
    };
    let mut p = Planner::new(Arc::new(profile), 1, 0.0);
    assert!(air_attacks(&p.thought(&w, 1)).is_empty());
}

#[test]
fn each_bomber_attacks_for_a_goal_of_its_own() {
    use crate::Piece;
    use crate::airfields::tests::BASE;
    let mut w = airfield(60.0);
    for y in [90.0, 20.0] {
        let mut other = w.buildings[2].clone();
        other.position = [80.0, y];
        w.buildings.push(other);
    }
    let mut p = planner(vec![likes_houses()]);
    // Three targets, but the stock has two bombers.
    let orders = p.thought(&w, 1);
    let on: Vec<Piece> = (air_attacks(&orders).into_iter())
        .filter_map(|c| match c {
            Command::AirAttack { base: BASE, on, .. } => *on,
            _ => None,
        })
        .collect();
    assert_eq!(on.len(), 2, "{orders:?}");
    assert_ne!(on[0], on[1]);
    let mut served: Vec<_> = [0, 1]
        .map(|berth| p.served(Member::Plane { base: BASE, berth }).cloned())
        .to_vec();
    served.sort();
    let mut goals: Vec<_> = on.iter().map(|&t| Some(Key::AirAttack(t))).collect();
    goals.sort();
    assert_eq!(served, goals);
}

#[test]
fn a_bomber_thats_out_isnt_taken_by_another_air_attack() {
    use crate::airfields::tests::BASE;
    let mut w = airfield(60.0);
    let mut p = planner(vec![likes_houses()]);
    // Only the first of its two bombers gets away.
    let orders = p.thought(&w, 1);
    let first = (orders.iter()).position(|o| matches!(o, Command::AirAttack { .. }));
    for order in orders.into_iter().take(first.unwrap() + 1) {
        w.apply(1, order).unwrap();
    }
    let hangar = &w.airbase(BASE).hangar;
    assert_eq!([0, 1].map(|i| hangar[i].out.is_some()), [true, false]);
    // Two more targets, for the one bomber left at home.
    for y in [90.0, 20.0] {
        let mut other = w.buildings[2].clone();
        other.position = [80.0, y];
        w.buildings.push(other);
    }
    w.time += 30.0;
    assert_eq!(air_attacks(&p.thought(&w, 1)).len(), 1);
    let berth = |berth| p.served(Member::Plane { base: BASE, berth });
    assert_eq!(berth(0), None);
    assert!(matches!(berth(1), Some(Key::AirAttack(_))));
}

#[test]
fn an_air_attack_cut_from_its_orders_doesnt_count_as_sent() {
    let mut w = airfield(60.0);
    let profile = |most: usize| Profile {
        max_ge_commands: most,
        ..profile(vec![likes_houses()])
    };
    // Room for the escort, not the attack after it.
    let mut p = Planner::new(Arc::new(profile(1)), 1, 0.0);
    assert!(air_attacks(&p.thought(&w, 1)).is_empty());
    w.time += 30.0;
    // With room again, it sends it at the next think.
    let mut q = Planner::new(Arc::new(profile(100)), 1, 0.0);
    std::mem::swap(&mut p.air, &mut q.air);
    assert_eq!(air_attacks(&q.thought(&w, 1)).len(), 2);
}

fn air_recons(orders: &[Command]) -> Vec<&Command> {
    (orders.iter())
        .filter(|c| matches!(c, Command::AirRecon { .. }))
        .collect()
}

/// A mood with one air recon goal and no deep explore goals.
fn air_recon_mood() -> Ego {
    let mut ego = mood();
    let exploration = &mut ego.goal_engine.exploration;
    exploration.deep_goals.num_goals = 0;
    exploration.air_recon_goals.num_goals = 1;
    ego
}

/// [`airfield`] under full fog, each side seeing what it does, its
/// fighters seeing 18 around them.
fn fogged_airfield() -> World {
    let mut w = airfield(100.0);
    let sight = data::Sight {
        range: 18.0,
        remote: 0.0,
    };
    w.rules.sights.insert(Id::from("fighter"), sight);
    w.set_fog(data::FogSetting::Full);
    w.tick();
    w
}

#[test]
fn it_sends_air_recon_from_its_airfield_to_explore() {
    use crate::airfields::tests::BASE;
    let w = fogged_airfield();
    let mut p = planner(vec![air_recon_mood()]);
    let orders = p.thought(&w, 1);
    let region = p.fighting.exploring(Key::AirRecon(0)).expect("a region");
    let recon = Command::AirRecon {
        base: BASE,
        at: w.regions.regions[region].centre,
    };
    assert_eq!(air_recons(&orders), [&recon], "{orders:?}");
}

#[test]
fn each_recon_plane_explores_for_a_goal_of_its_own() {
    use crate::airfields::tests::BASE;
    let w = fogged_airfield();
    let mut ego = air_recon_mood();
    ego.goal_engine.exploration.air_recon_goals.num_goals = 2;
    let mut p = planner(vec![ego]);
    let orders = p.thought(&w, 1);
    assert_eq!(air_recons(&orders).len(), 2, "{orders:?}");
    // The stock's two fighters, one on each.
    let mut on: Vec<_> = [2, 3]
        .map(|berth| p.served(Member::Plane { base: BASE, berth }).cloned())
        .to_vec();
    on.sort();
    assert_eq!(on, [Some(Key::AirRecon(0)), Some(Key::AirRecon(1))]);
}

#[test]
fn a_plane_that_cant_see_doesnt_explore() {
    let mut w = fogged_airfield();
    w.rules.sights.remove(&Id::from("fighter"));
    let mut p = planner(vec![air_recon_mood()]);
    assert!(air_recons(&p.thought(&w, 1)).is_empty());
    assert!(!p.carried_out(&Key::AirRecon(0)));
}

#[test]
fn a_side_with_no_recon_group_makes_no_air_recon_goal() {
    let mut w = fogged_airfield();
    for field in w.rules.airfields.values_mut() {
        (field.groups).retain(|g| !g.jobs.contains(&data::AirJob::Recon));
    }
    let mut p = planner(vec![air_recon_mood()]);
    assert!(air_recons(&p.thought(&w, 1)).is_empty());
    assert_eq!(p.fighting.exploring(Key::AirRecon(0)), None);
}

#[test]
fn an_airfield_sends_no_more_recon_while_its_recon_is_out() {
    let mut w = fogged_airfield();
    let mut p = planner(vec![air_recon_mood()]);
    let orders = p.thought(&w, 1);
    assert_eq!(air_recons(&orders).len(), 1);
    for order in orders {
        w.apply(1, order).unwrap();
    }
    assert!(
        w.sorties
            .iter()
            .any(|s| matches!(s.job, crate::Job::Recon(_)))
    );
    w.time += 30.0;
    assert!(air_recons(&p.thought(&w, 1)).is_empty());
}

#[test]
fn a_ground_explore_goal_takes_no_aircraft() {
    let w = fogged_airfield();
    let mut ego = air_recon_mood();
    let exploration = &mut ego.goal_engine.exploration;
    (
        exploration.deep_goals.num_goals,
        exploration.air_recon_goals.num_goals,
    ) = (1, 0);
    let mut p = planner(vec![ego]);
    assert!(air_recons(&p.thought(&w, 1)).is_empty());
}

/// Player 1's mortarman at 10,10 worth 50, its mortar reaching `range`, and
/// player 2's house at 10,30, in two halves of the map.
fn mortar_and_house(range: f32) -> World {
    let mortar = data::Weapon {
        bombard: true,
        area: 2.0,
        ..testing::rifle(range, 10.0)
    };
    let mut w = testing::battle(
        &[1],
        vec![testing::soldier(vec![mortar])],
        testing::at_war(),
    );
    w.add_buildings(&[testing::building(9, 2, [10.0, 30.0])]);
    rated_halves(&mut w);
    w
}

fn bombards(orders: &[Command]) -> Vec<&Command> {
    (orders.iter())
        .filter(|c| matches!(c, Command::Bombard { .. }))
        .collect()
}

#[test]
fn it_bombards_a_building_its_bombarder_already_reaches() {
    use crate::{Piece, Shelled};
    let mut w = mortar_and_house(50.0);
    // Across in the other half, where the attack on it doesn't hold the
    // mortarman.
    w.buildings[0].position = [50.0, 10.0];
    let mut ego = likes_houses();
    ego.goal_engine.combat.attack_commit_distance = 0;
    let orders = planner(vec![ego]).thought(&w, 1);
    let shell = Command::Bombard {
        organization: 0,
        target: Shelled::Thing(Piece::Building(0)),
    };
    assert_eq!(bombards(&orders), [&shell], "{orders:?}");
}

// computer-players#bombard-order
#[test]
fn it_repeats_its_bombard_order_at_each_plan() {
    let mut w = mortar_and_house(50.0);
    let goal = shell_house(50.0);
    let p = serving(&[0], goal.key.clone());
    let given = |w: &World| super::choosing::unit_orders(&p, w, &goal.key, &goal.work, 0, None);
    let first = given(&w);
    assert_eq!(bombards(&first).len(), 1);
    w.apply(1, first[0].clone()).unwrap();
    assert!(w.organizations[0].task.bombarding);
    assert_eq!(given(&w), first);
    // Which takes a column out of a fight that has interrupted the shelling.
    w.organizations[0].formations[0].aggressive = false;
    w.organizations[0].engaged = vec![Piece::Building(0)];
    let again = given(&w);
    assert_eq!(again, first);
    w.apply(1, again[0].clone()).unwrap();
    assert!(w.organizations[0].engaged.is_empty());
    assert!(w.organizations[0].task.bombarding);
}

// computer-players#bombard-targets
#[test]
fn it_bombards_a_remembered_building_as_one_fighting_while_it_is() {
    let shells = |shooting: bool| {
        let mut w = mortar_and_house(50.0);
        w.buildings[0].position = [50.0, 10.0];
        remembers(&mut w, 0);
        w.buildings[0].target = shooting.then_some(crate::Target::Unit(0));
        let mut ego = likes_houses();
        let combat = &mut ego.goal_engine.combat;
        combat.attack_commit_distance = 0;
        combat.bombardement.unengaged_target_multiplier = 0.0;
        !bombards(&planner(vec![ego]).thought(&w, 1)).is_empty()
    };
    assert!(!shells(false));
    assert!(shells(true));
}

#[test]
fn it_never_moves_anything_to_bombard() {
    let w = mortar_and_house(10.0);
    let orders = planner(vec![likes_houses()]).thought(&w, 1);
    assert!(bombards(&orders).is_empty(), "{orders:?}");
}

#[test]
fn it_bombards_a_unit_only_while_its_fighting() {
    let mortar = data::Weapon {
        bombard: true,
        area: 2.0,
        ..testing::rifle(30.0, 10.0)
    };
    let mut w = testing::battle(
        &[1, 2],
        vec![testing::soldier(vec![mortar]), testing::soldier(Vec::new())],
        testing::at_war(),
    );
    rated_halves(&mut w);
    let mut ego = mood();
    likes(&mut ego, "squad", 500.0);
    assert!(!w.fighting(1));
    let orders = planner(vec![ego]).thought(&w, 1);
    assert!(bombards(&orders).is_empty(), "{orders:?}");
}

/// A bombard goal on player 2's house with `priority`.
fn shell_house(priority: f32) -> super::planner::Goal {
    use super::planner::{Goal, Key, Work};
    use crate::Piece;
    Goal {
        key: Key::Bombard(Piece::Building(0)),
        priority,
        cost: 0.0,
        work: Work::Bombard {
            target: Piece::Building(0),
        },
    }
}

#[test]
fn a_bombard_goal_takes_its_bombarder_from_a_fight_ranked_above() {
    use super::planner::Key;
    use crate::Piece;
    let mut w = mortar_and_house(50.0);
    w.buildings[0].position = [50.0, 10.0];
    let p = planner(vec![mood()]);
    let goals = vec![fight(0, false, 1000.0, &w), shell_house(50.0)];
    let serving = shared_out(&p, &w, goals);
    let shelling = Some(&Key::Bombard(Piece::Building(0)));
    assert_eq!(serving.get(&Member::Organization(0)), shelling);
    // But not from an attack nearby that has given it orders.
    for (ordered, on) in [(false, shelling), (true, Some(&Key::Attack(1)))] {
        let mut p = planner(vec![mood()]);
        p.serve(Member::Organization(0), Key::Attack(1));
        if ordered {
            p.fighting.told([(0, Told::Orders)].into());
        }
        let goals = vec![fight(1, true, 1000.0, &w), shell_house(50.0)];
        let serving = shared_out(&p, &w, goals);
        assert_eq!(serving.get(&Member::Organization(0)), on);
    }
}

/// [`mortar_and_house`], the mortar reaching `mortar`, with the house at
/// `house` and a bunker of player 1's at `[60.0, 10.0]` whose own
/// bombarding weapon reaches 50.
fn bunker_mortar_and_house(mortar: f32, house: [f32; 2]) -> World {
    let mut w = mortar_and_house(mortar);
    w.buildings[0].position = house;
    let mut bunker = testing::building(10, 1, [60.0, 10.0]);
    bunker.template = "bunker".into();
    bunker.fighter.weapons = vec![data::Weapon {
        bombard: true,
        area: 2.0,
        ..testing::rifle(50.0, 10.0)
    }];
    w.add_buildings(&[bunker]);
    testing::rate(&mut w, "bunker", 50.0);
    testing::rate(&mut w, "soldier", 50.0);
    w
}

#[test]
fn a_building_in_reach_holds_a_bombard_goal_but_shells_nothing() {
    use super::planner::Key;
    use crate::Piece;
    let shelling = Key::Bombard(Piece::Building(0));
    // The mortarman can't reach the house; the bunker can.
    let w = bunker_mortar_and_house(10.0, [50.0, 10.0]);
    let p = planner(vec![mood()]);
    let serving = shared_out(&p, &w, vec![shell_house(50.0)]);
    assert_eq!(serving.get(&Member::Building(1)), Some(&shelling));
    // It's never ordered, as it would refuse.
    let mut ego = likes_houses();
    ego.goal_engine.combat.attack_commit_distance = 0;
    let orders = planner(vec![ego]).thought(&w, 1);
    assert!(bombards(&orders).is_empty(), "{orders:?}");
    // Holding the one bombarder it wants, the goal still gets a mortarman
    // that could shell the house, left over.
    let w = bunker_mortar_and_house(50.0, [50.0, 10.0]);
    let mut p = planner(vec![mood()]);
    p.serve(Member::Building(1), shelling.clone());
    let serving = shared_out(&p, &w, vec![shell_house(50.0)]);
    assert_eq!(serving.get(&Member::Building(1)), Some(&shelling));
    assert_eq!(serving.get(&Member::Organization(0)), Some(&shelling));
}

#[test]
fn a_side_whose_only_bombarder_is_a_building_has_bombard_goals() {
    let mut w = bunker_mortar_and_house(10.0, [50.0, 10.0]);
    w.units[0].fighter_mut().weapons.clear();
    let mut p = planner(vec![likes_houses()]);
    p.thought(&w, 1);
    let mut memory = Vec::new();
    let picture = super::picture::Picture::new(&w, 1, &mut memory);
    assert!(!super::bombarding::goals(&mut p, &picture).is_empty());
}

#[test]
fn a_building_bombards_only_what_its_weapon_reaches_until_it_holds_the_goal() {
    use super::planner::Key;
    use crate::Piece;
    let shelling = Key::Bombard(Piece::Building(0));
    // 60 from the bunker, past its 50.
    let w = bunker_mortar_and_house(10.0, [60.0, 70.0]);
    let mut p = planner(vec![mood()]);
    let serving = shared_out(&p, &w, vec![shell_house(50.0)]);
    assert_eq!(serving.get(&Member::Building(1)), None);
    // Once on it, it stays however far the target is.
    p.serve(Member::Building(1), shelling.clone());
    let serving = shared_out(&p, &w, vec![shell_house(50.0)]);
    assert_eq!(serving.get(&Member::Building(1)), Some(&shelling));
}

#[test]
fn a_regiment_bombards_only_what_its_first_weapon_reaches_until_it_holds_the_goal() {
    use super::planner::Key;
    use crate::Piece;
    let shelling = Key::Bombard(Piece::Building(0));
    let holds = |w: &World, p: &Planner| {
        let serving = shared_out(p, w, vec![shell_house(50.0)]);
        serving.get(&Member::Organization(0)) == Some(&shelling)
    };
    let mut p = planner(vec![mood()]);
    // The house is 40 off, centre to centre.
    let mut w = mortar_and_house(39.0);
    w.buildings[0].position = [50.0, 10.0];
    assert!(!holds(&w, &p));
    w.units[0].fighter_mut().weapons[0].range = 41.0;
    assert!(holds(&w, &p));
    // A longer second weapon doesn't count.
    let mut weapons = vec![testing::mortar(39.0), testing::mortar(60.0)];
    w.units[0].fighter_mut().weapons = weapons.clone();
    assert!(!holds(&w, &p));
    weapons.reverse();
    w.units[0].fighter_mut().weapons = weapons;
    assert!(holds(&w, &p));
    // Once on it, it stays however far the target is.
    w.units[0].fighter_mut().weapons = vec![testing::mortar(10.0)];
    assert!(!holds(&w, &p));
    p.serve(Member::Organization(0), shelling.clone());
    assert!(holds(&w, &p));
}

#[test]
fn a_regiments_first_member_to_reach_anywhere_decides_what_it_bombards() {
    let mut w = testing::battle(
        &[1, 1, 1],
        [0.0, 20.0, 60.0]
            .map(|range| testing::soldier(vec![testing::mortar(range)]))
            .into(),
        testing::at_war(),
    );
    for u in [1, 2] {
        w.units[u].organization = 0;
        w.organizations[0].units.push(u);
        w.organizations[u].units.clear();
    }
    assert_eq!(w.first_bombard_range(0), Some(20.0));
    w.units[1].fighter_mut().weapons.clear();
    assert_eq!(w.first_bombard_range(0), Some(60.0));
    w.units[2].fighter_mut().weapons.clear();
    assert_eq!(w.first_bombard_range(0), None);
}

#[test]
fn a_regiments_bombard_reach_is_to_where_its_target_really_is() {
    use super::planner::{Goal, Key, Work};
    use crate::Piece;
    let mut w = testing::battle(
        &[1, 2],
        vec![
            testing::soldier(vec![testing::mortar(30.0)]),
            testing::soldier(Vec::new()),
        ],
        testing::at_war(),
    );
    rated_halves(&mut w);
    testing::rate(&mut w, "soldier", 50.0);
    let target = Piece::Organization(1);
    let goal = Goal {
        key: Key::Bombard(target),
        priority: 50.0,
        cost: 0.0,
        work: Work::Bombard { target },
    };
    let p = planner(vec![mood()]);
    for (really, taken) in [([10.0, 70.0], false), ([10.0, 20.0], true)] {
        testing::put_organization(&mut w, 1, really);
        let serving = shared_out(&p, &w, vec![goal.clone()]);
        assert_eq!(serving.contains_key(&Member::Organization(0)), taken);
    }
}

#[test]
fn a_regiments_bombard_reach_is_from_its_own_position() {
    let mut w = mortar_and_house(30.0);
    w.buildings[0].position = [50.0, 10.0];
    assert!(!w.lone(0));
    let p = planner(vec![mood()]);
    for (own, taken) in [([10.0, 10.0], false), ([25.0, 10.0], true)] {
        testing::put_organization(&mut w, 0, own);
        let serving = shared_out(&p, &w, vec![shell_house(50.0)]);
        assert_eq!(serving.contains_key(&Member::Organization(0)), taken);
    }
}

/// A mood using operation `id` on enemy buildings, worth `base`.
fn spies_on_buildings(ego: &mut Ego, id: &str, base: f32) {
    use data::sai::{ActorRequirements, GeneralPower, Named, PowerLocation, PowerPriority};
    ego.goal_engine.general_powers.power.push(GeneralPower {
        ability_ids: Some(Id::from(id)),
        location: PowerLocation {
            kind: Some(Id::from("ON_ACTOR")),
            actor_requirements: ActorRequirements {
                must_be_enemy: true,
                required_property: vec![Named {
                    ids: Some(Id::from("building")),
                }],
                ..Default::default()
            },
            ..Default::default()
        },
        priority: PowerPriority {
            base,
            fuzzy_factor: 0.0,
            ..Default::default()
        },
    });
}

/// Player 1's man at 10,10 and player 2's house at 50,10, player 1's
/// general holding `experience` and operations of `costs`, each lifting
/// the fog.
fn general(experience: f32, costs: &[f32]) -> World {
    let mut w = testing::battle(&[1], vec![testing::soldier(Vec::new())], testing::at_war());
    w.add_buildings(&[testing::building(9, 2, [50.0, 10.0])]);
    w.rules.kinds.insert(Id::from("house"), kind(&["building"]));
    halves(&mut w);
    let ops = (costs.iter().enumerate())
        .map(|(i, &cost)| {
            let id = Id::from(format!("spy{i}").as_str());
            w.rules
                .operations
                .insert(id.clone(), data::Operation::Reveal { seconds: 10.0 });
            crate::SpecialOp::new(id, cost, 60.0)
        })
        .collect();
    w.lead(1, experience, None, ops);
    w
}

fn operations(orders: &[Command]) -> Vec<&Command> {
    (orders.iter())
        .filter(|c| matches!(c, Command::Operate { .. }))
        .collect()
}

#[test]
fn it_uses_its_generals_operation_on_what_its_mood_aims_it_at() {
    use crate::Piece;
    let w = general(100.0, &[50.0]);
    let mut ego = mood();
    spies_on_buildings(&mut ego, "spy0", 200.0);
    let orders = planner(vec![ego]).thought(&w, 1);
    let spy = Command::Operate {
        operation: 0,
        at: [50.0, 10.0],
        on: Some(Piece::Building(0)),
    };
    assert_eq!(operations(&orders), [&spy], "{orders:?}");
}

#[test]
fn it_stops_at_the_first_operation_it_cant_afford() {
    let w = general(40.0, &[50.0, 10.0]);
    let mut ego = mood();
    // The dear one always comes first: the cheap one has no weight, but
    // scores for the money it brings.
    spies_on_buildings(&mut ego, "spy0", 200.0);
    spies_on_buildings(&mut ego, "spy1", 0.0);
    let brings = &mut ego.goal_engine.general_powers.power[1]
        .priority
        .economy_generated;
    brings.multiplier = 1.0;
    brings.resource.push(data::sai::Generated {
        ids: Some(Id::from("money")),
        amount: 100.0,
    });
    let orders = planner(vec![ego.clone()]).thought(&w, 1);
    assert!(operations(&orders).is_empty(), "{orders:?}");
    // With enough for the first, both are used.
    let w = general(60.0, &[50.0, 10.0]);
    assert_eq!(operations(&planner(vec![ego]).thought(&w, 1)).len(), 2);
}

#[test]
fn a_change_of_mood_draws_its_operations_order_afresh() {
    let surrendered = |min: f32, max: f32| Filter {
        stat: Some(Id::from("SETTLEMENTS_SURRENDERED")),
        min,
        max,
        statistic: Some(Statistic::Count(data::Count::SettlementsSurrendered)),
    };
    // Both moods list both operations, but only one has any weight in each,
    // so always comes first.
    let mut first = filtered_by("first", surrendered(0.0, 1.0));
    spies_on_buildings(&mut first, "spy0", 200.0);
    spies_on_buildings(&mut first, "spy1", 0.0);
    let mut second = filtered_by("second", surrendered(2.0, 100.0));
    spies_on_buildings(&mut second, "spy0", 0.0);
    spies_on_buildings(&mut second, "spy1", 200.0);
    // It can't afford either, so nothing it finds has the order redrawn.
    let mut w = general(40.0, &[50.0, 50.0]);
    let mut p = planner(vec![first, second]);
    assert!(operations(&p.thought(&w, 1)).is_empty());
    assert_eq!(p.mood(), Some(&Id::from("first")));
    // It can now afford one: the first in its new mood's order.
    w.commanders.get_mut(&1).unwrap().experience = 50.0;
    w.count(1, data::Count::SettlementsSurrendered, 2.0);
    w.time += 60.0;
    let orders = p.thought(&w, 1);
    assert_eq!(p.mood(), Some(&Id::from("second")));
    assert!(
        matches!(
            operations(&orders)[..],
            [Command::Operate { operation: 1, .. }]
        ),
        "{orders:?}"
    );
}

#[test]
fn it_never_uses_an_operation_its_mood_doesnt_list() {
    let w = general(100.0, &[50.0]);
    let mut ego = mood();
    spies_on_buildings(&mut ego, "other", 200.0);
    let orders = planner(vec![ego]).thought(&w, 1);
    assert!(operations(&orders).is_empty(), "{orders:?}");
}

#[test]
fn a_place_is_ruled_out_by_a_factor_below_its_minimum() {
    use data::sai::{ActorRequirements, GeneralPower, PowerLocation, PowerPriority, Tally};
    let mut w = general(100.0, &[50.0]);
    rate(&mut w, "soldier", 50.0);
    // Round its own man, weighing its own strength in reach.
    let near_its_own = |minimum: f32| {
        let mut ego = mood();
        ego.goal_engine.general_powers.power.push(GeneralPower {
            ability_ids: Some(Id::from("spy0")),
            location: PowerLocation {
                kind: Some(Id::from("NEAR_ACTOR")),
                actor_requirements: ActorRequirements {
                    must_be_owned: true,
                    ..Default::default()
                },
                ..Default::default()
            },
            priority: PowerPriority {
                base: 100.0,
                fuzzy_factor: 0.0,
                cv: Tally {
                    minimum,
                    multiplier: 1.0,
                    consider_owned: true,
                    ..Default::default()
                },
                ..Default::default()
            },
        });
        ego
    };
    // An operation that reaches nothing round where it's aimed counts
    // nothing in reach.
    let orders = planner(vec![near_its_own(0.0)]).thought(&w, 1);
    assert_eq!(operations(&orders).len(), 1, "{orders:?}");
    let orders = planner(vec![near_its_own(1.0)]).thought(&w, 1);
    assert!(operations(&orders).is_empty(), "{orders:?}");
}

#[test]
fn it_drops_a_crate_aimed_by_its_own_man_where_theres_room() {
    use data::sai::{ActorRequirements, GeneralPower, PowerLocation, PowerPriority};
    let mut w = general(100.0, &[50.0]);
    let crate_ = Id::from("house");
    w.rules
        .drops
        .insert(crate_.clone(), testing::building(9, 1, [0.0, 0.0]));
    let drop = testing::summoning("house");
    w.rules.operations.insert(Id::from("spy0"), drop);
    let mut ego = mood();
    let mut location = PowerLocation {
        kind: Some(Id::from("NEAR_ACTOR")),
        actor_requirements: ActorRequirements {
            must_be_owned: true,
            ..Default::default()
        },
        ..Default::default()
    };
    // Right on its man, who's in the crate's way.
    location.placement.radius = 0.0;
    location.placement.num_candidates = 1;
    ego.goal_engine.general_powers.power.push(GeneralPower {
        ability_ids: Some(Id::from("spy0")),
        location,
        priority: PowerPriority {
            base: 100.0,
            fuzzy_factor: 0.0,
            ..Default::default()
        },
    });
    w.units[0].shape = Some(data::Shape::Circle { radius: 1.0 });
    let man = w.units[0].position;
    let orders = planner(vec![ego]).thought(&w, 1);
    let [Command::Operate { at, .. }] = operations(&orders)[..] else {
        panic!("{orders:?}");
    };
    assert_ne!(*at, man);
    assert_eq!(w.drop_spot(&crate_, *at), Some(*at));
}

/// `w` with the game's team-command flare templates.
fn with_flares(mut w: World) -> World {
    let flare = |command: &str, on_thing| data::Flare {
        command: command.into(),
        on_thing,
        duration: 180.0,
        offset: [0.0, 0.0, 7.0],
        all_allies: [1.0; 3],
    };
    for (id, command, on_thing) in [
        ("attack_actor_flare", "kill", true),
        ("attack_location_flare", "kill", false),
        ("defend_actor_flare", "guard", true),
        ("defend_location_flare", "guard", false),
        ("build_actor_flare", "construct", true),
        ("build_location_flare", "construct", false),
    ] {
        w.rules.flares.insert(id.into(), flare(command, on_thing));
    }
    w
}

fn flare(command: &str, to: Option<u32>, aimed: crate::FlareAim) -> Command {
    Command::Flare {
        command: command.into(),
        to,
        aimed,
    }
}

/// Player 1's rifleman and its ally player 3's, both in the left half.
fn allies() -> World {
    let fighters = (0..2)
        .map(|_| testing::soldier(vec![testing::rifle(12.0, 10.0)]))
        .collect();
    let mut w = with_flares(testing::battle(&[1, 3], fighters, testing::at_war()));
    rated_halves(&mut w);
    w
}

#[test]
fn it_guards_the_centre_of_a_region_its_ally_flares_a_place_in() {
    let mut w = allies();
    let at = [60.0, 20.0];
    let mut p = planner(vec![mood()]);
    let guards = |orders: Vec<Command>| orders.contains(&guard_centre(&w, 0, at));
    assert!(!guards(p.thought(&w, 1)));
    let centre = guard_centre(&w, 0, at);
    w.apply(3, flare("team_defend", None, crate::FlareAim::Place(at)))
        .unwrap();
    w.time += 60.0;
    let orders = p.thought(&w, 1);
    assert!(orders.contains(&centre), "{orders:?}");
}

/// Player 1's order to `organization` to guard the centre of the region
/// `at` is in.
fn guard_centre(w: &World, organization: usize, at: [f32; 2]) -> Command {
    Command::Guard {
        organization,
        to: w.regions.regions[w.regions.at(at).unwrap()].centre,
        facing: None,
    }
}

// computer-players#region-defend-orders
#[test]
fn a_flared_thing_is_guarded_where_theres_nothing_to_defend() {
    use super::planner::{Approach, Work};
    let house = testing::building(9, 3, [60.0, 60.0]);
    let barn = testing::building(10, 3, [60.0, 50.0]);
    let w = testing::with_buildings(allies(), &[house, barn]);
    let [house, barn] = [0, 1].map(Piece::Building);
    let place = [60.0, 20.0];
    // Each flare's thing, if it's on one, with its priority and whether
    // it's the computer player's own.
    let guards = |ego: Ego, flares: &[(Option<Piece>, f32, bool)]| {
        let picture = super::picture::Picture::new(&w, 1, &mut Vec::new());
        let mut p = planner(vec![ego]);
        p.flares.put_heeded(
            (flares.iter())
                .map(|&(on, priority, internal)| super::flares::Heeded {
                    asks: super::flares::Asks::Defend,
                    on,
                    region: picture.region(place),
                    priority,
                    additive: false,
                    own_goal: false,
                    internal,
                })
                .collect(),
        );
        let key = Key::Defend(picture.region(place).unwrap());
        let goals = super::fighting::goals(&mut p, &picture);
        let goal = goals.into_iter().find(|g| g.key == key).unwrap();
        match goal.work {
            Work::Force { approach, .. } => approach,
            work => panic!("{work:?}"),
        }
    };
    let flared = |flares: &[_]| guards(mood(), flares);
    let on = |piece, priority| (Some(piece), priority, false);
    let at = |priority| (None, priority, false);
    assert_eq!(flared(&[on(barn, 1.0)]), Approach::GuardPiece(barn));
    // The first stronger than all before it, however strong those after.
    let both = [on(barn, 1.0), on(house, 2.0)];
    assert_eq!(flared(&both), Approach::GuardPiece(barn));
    let after = [at(2.0), on(barn, 1.0), on(house, 3.0)];
    assert_eq!(flared(&after), Approach::GuardPiece(house));
    assert_eq!(flared(&[at(2.0), on(barn, 2.0)]), Approach::Guard);
    // Its own never are, nor do they outdo the others.
    assert_eq!(flared(&[(Some(barn), 1.0, true)]), Approach::Guard);
    let own_first = [(Some(barn), 9.0, true), on(house, 1.0)];
    assert_eq!(flared(&own_first), Approach::GuardPiece(house));
    // What's worth defending there goes before any flared.
    let mut ego = likes_houses();
    let combat = &mut ego.goal_engine.combat;
    combat.teamwork.defend_friendly_kingdom_actor_multiplier = 1.0;
    let worth = guards(ego, &[at(9.0)]);
    assert!(matches!(worth, Approach::GuardPiece(_)), "{worth:?}");
}

// computer-players#region-defend-orders
#[test]
fn a_defender_already_on_guard_isnt_ordered_again() {
    use super::planner::Approach;
    let mut w = testing::with_buildings(allies(), &[testing::building(9, 1, [60.0, 60.0])]);
    let house = Piece::Building(0);
    let to = [60.0, 40.0];
    let key = Key::Defend(w.regions.at(to).unwrap());
    let mut p = planner(vec![mood()]);
    p.serve(Member::Organization(0), key.clone());
    let given = |w: &World, approach: Approach| {
        let mut goal = fight(0, false, 1.0, w);
        let super::planner::Work::Force {
            approach: a, to: t, ..
        } = &mut goal.work
        else {
            unreachable!()
        };
        (*a, *t) = (approach, to);
        super::choosing::unit_orders(&p, w, &key, &goal.work, 0, None)
    };
    for approach in [Approach::Guard, Approach::GuardPiece(house)] {
        // Headed there by a plain move, it's still to be put on guard.
        w.apply(1, Approach::Move.order(0, to)).unwrap();
        let order = approach.order(0, to);
        assert_eq!(given(&w, approach), std::slice::from_ref(&order));
        w.apply(1, order).unwrap();
        assert_eq!(given(&w, approach), []);
    }
    // Guarding a thing isn't guarding a place.
    assert_eq!(given(&w, Approach::Guard).len(), 1);
}

// computer-players#region-defend-orders
#[test]
fn defenders_on_their_way_in_a_group_arent_ordered_again() {
    use super::planner::Approach;
    let mut w = strips(&[1, 1], &[(0, 5.0), (0, 9.0)]);
    w.add_buildings(&[testing::building(90, 1, [70.0, 40.0])]);
    let key = Key::Defend(w.regions.at([70.0, 40.0]).unwrap());
    let p = serving(&[0, 1], key.clone());
    let to = [70.0, 40.0];
    for approach in [Approach::GuardPiece(Piece::Building(0)), Approach::Guard] {
        let mut goal = fight(0, false, 1.0, &w);
        let super::planner::Work::Force {
            approach: a, to: t, ..
        } = &mut goal.work
        else {
            unreachable!()
        };
        (*a, *t) = (approach, to);
        let given = |w: &World| -> Vec<Command> {
            (0..2)
                .flat_map(|r| super::choosing::unit_orders(&p, w, &key, &goal.work, r, None))
                .collect()
        };
        let orders = given(&w);
        assert_eq!(orders, [0, 1].map(|r| approach.order(r, to)));
        let group = Command::Group {
            orders,
            selection: None,
        };
        w.apply(1, group).unwrap();
        testing::run(&mut w, 0.5);
        assert!(w.underway(0) && w.underway(1));
        assert_eq!(given(&w), []);
    }
}

#[test]
fn an_ally_who_has_held_something_fixed_cuts_a_regions_defence() {
    let mut w = testing::headquarters();
    halves(&mut w);
    let mut ego = mood();
    likes(&mut ego, "house", 100.0);
    let mut p = planner(vec![ego]);
    let defence = |w: &World, p: &mut Planner| {
        let picture = super::picture::Picture::new(w, 1, &mut Vec::new());
        let goals = super::fighting::goals(p, &picture);
        let key = super::planner::Key::Defend(0);
        (goals.iter().find(|g| g.key == key)).map(|g| g.priority)
    };
    // 100^0.5 × 2.
    assert_eq!(defence(&w, &mut p), Some(20.0));
    // Its ally's, after it in the map's order, is worth no more.
    w.add_buildings(&[testing::building(90, 3, [20.0, 40.0])]);
    assert_eq!(defence(&w, &mut p), Some(4.0));
    // Nor does it matter that the ally loses it.
    w.buildings[1].owner = 1;
    assert_eq!(defence(&w, &mut p), Some(4.0));
}

#[test]
fn it_guards_a_unit_its_ally_flares_for_defence() {
    let mut w = allies();
    w.units[1].position = [60.0, 20.0];
    let piece = crate::Piece::Organization(1);
    w.apply(3, flare("team_defend", None, crate::FlareAim::Thing(piece)))
        .unwrap();
    let orders = planner(vec![mood()]).thought(&w, 1);
    assert!(
        orders.contains(&Command::GuardPiece {
            organization: 0,
            piece,
        }),
        "{orders:?}"
    );
}

/// The priorities of player 1's goals to defend the organization at `r`
/// and the region it's in.
fn defences(w: &World, p: &mut Planner, r: usize) -> (Option<f32>, Option<f32>) {
    let picture = super::picture::Picture::new(w, 1, &mut Vec::new());
    p.flares.heed(&picture, 0.0, 99999.0);
    let goals = super::fighting::goals(p, &picture);
    let of = |key| goals.iter().find(|g| g.key == key).map(|g| g.priority);
    let region = picture.region(w.centre(r)).unwrap();
    (
        of(super::planner::Key::DefendThing(
            crate::Piece::Organization(r),
        )),
        of(super::planner::Key::Defend(region)),
    )
}

#[test]
fn a_flared_units_defence_is_worth_its_flare_however_its_kind_is_liked() {
    let mut w = allies();
    w.units[1].position = [60.0, 20.0];
    let on = crate::FlareAim::Thing(crate::Piece::Organization(1));
    w.apply(3, flare("team_defend", None, on)).unwrap();
    let mut ego = mood();
    likes(&mut ego, "squad", 1000.0);
    let mut p = planner(vec![ego]);
    assert_eq!(defences(&w, &mut p, 1), (Some(99999.0), None));
}

#[test]
fn a_flare_on_a_unit_that_stops_moving_goes_to_its_regions_defence() {
    let mut w = allies();
    w.units[1].position = [60.0, 20.0];
    let on = crate::FlareAim::Thing(crate::Piece::Organization(1));
    // By a trigger, so it lasts longer than its template says.
    assert!(w.flare_by_trigger(3, &"defend_actor_flare".into(), on, 300.0));
    let mut p = planner(vec![mood()]);
    assert_eq!(defences(&w, &mut p, 1), (Some(20000.0), None));
    let speed = std::mem::take(&mut w.units[1].speed_max);
    w.time += 10.0;
    let (thing, region) = defences(&w, &mut p, 1);
    assert_eq!(thing, None);
    assert!(region.is_some_and(|r| r >= 20000.0), "{region:?}");
    // Its own goal doesn't come back once it moves again, until it's
    // flared anew.
    w.units[1].speed_max = speed;
    w.time += 10.0;
    assert_eq!(defences(&w, &mut p, 1), (None, None));
    w.time += 60.0;
    w.apply(3, flare("team_defend", None, on)).unwrap();
    assert_eq!(defences(&w, &mut p, 1), (Some(99999.0), None));
}

#[test]
fn a_flare_on_a_truck_that_unpacks_goes_to_its_regions_defence() {
    let mut w = allies();
    let r = testing::owned_truck(&mut w, 3, [50.0, 50.0]);
    let on = crate::FlareAim::Thing(crate::Piece::Organization(r));
    w.apply(3, flare("team_defend", None, on)).unwrap();
    let mut p = planner(vec![mood()]);
    assert_eq!(defences(&w, &mut p, r).0, Some(99999.0));
    let unpack = Command::Unpack {
        organization: r,
        at: [50.0, 60.0],
        facing: [0.0, 1.0],
    };
    w.apply(3, unpack).unwrap();
    testing::run_until(&mut w, 60.0, |w| w.organizations[r].unpacked_into.is_some());
    testing::run(&mut w, 1.0);
    let (thing, region) = defences(&w, &mut p, r);
    assert_eq!(thing, None);
    assert!(region.is_some_and(|r| r >= 99999.0), "{region:?}");
}

// computer-players#answering-bombardment
#[test]
fn only_a_hit_remembered_as_it_reacts_has_its_bombarder_flared() {
    let mut w = testing::skirmish();
    halves(&mut w);
    let gun = crate::Target::Unit(w.organizations[1].units[0]);
    let mut p = planner(vec![mood()]);
    p.thought(&w, 1);
    // Forgotten again before the next.
    w.time += 0.5;
    w.shell(Piece::Organization(0), gun, 0.0);
    p.thought(&w, 1);
    w.time += 10.0;
    p.thought(&w, 1);
    assert!(p.flares.own().is_empty(), "{:?}", p.flares.own());
    w.shell(Piece::Organization(0), gun, 0.0);
    w.time += 0.5;
    p.thought(&w, 1);
    assert!(p.flares.own().is_empty(), "{:?}", p.flares.own());
    w.time += 10.0;
    w.shell(Piece::Organization(0), gun, 0.0);
    p.thought(&w, 1);
    let own: Vec<_> = p.flares.own().iter().map(|f| f.on).collect();
    assert_eq!(own, [Some(Piece::Organization(1))]);
}

// computer-players#attack-priority
#[test]
fn a_flare_on_a_thing_counts_from_where_the_thing_is_now() {
    use super::flares::{Asks, Own};
    let mut w = with_flares(strips(&[1, 2, 3], &[(0, 5.0), (1, 5.0), (0, 9.0)]));
    let enemy = Piece::Organization(1);
    w.apply(3, flare("team_attack", None, crate::FlareAim::Thing(enemy)))
        .unwrap();
    let mut p = planner(vec![mood()]);
    let own = Own {
        asks: Asks::Attack,
        on: Some(enemy),
        at: w.centre(1),
        priority: 1000.0,
        additive: false,
        ends: 90.0,
    };
    p.flares.place(&w, 1, own);
    let mut regions = |w: &World| -> Vec<Option<usize>> {
        let picture = super::picture::Picture::new(w, 1, &mut Vec::new());
        p.flares.heed(&picture, 0.0, 99999.0);
        p.flares.heeded().iter().map(|f| f.region).collect()
    };
    assert_eq!(regions(&w), [Some(1); 2]);
    // Gone two strips on, in sight or out of it.
    let there = w.regions.regions[3].centre;
    testing::shift(&mut w, 1, there);
    assert!(w.sees_flare(1, &w.flares[0]));
    assert_eq!(regions(&w), [Some(3); 2]);
    w.set_fog(data::FogSetting::Full);
    w.tick();
    assert!(!w.sees_flare(1, &w.flares[0]));
    assert_eq!(regions(&w), [Some(3); 2]);
}

// computer-players#team-command-goals
#[test]
fn a_triggers_flare_makes_a_goal_only_for_a_computer_player_there_as_its_placed() {
    let mut w = allies();
    w.time = 50.0;
    let on = crate::FlareAim::Thing(Piece::Organization(1));
    // However much longer or shorter it lasts than its template says.
    for seconds in [30.0, 1e9] {
        w.flares.clear();
        assert!(w.flare_by_trigger(3, &"defend_actor_flare".into(), on, seconds));
        let picture = super::picture::Picture::new(&w, 1, &mut Vec::new());
        let makes_goal = |since| {
            let mut flares = super::flares::Flares::default();
            flares.heed(&picture, since, 99999.0);
            flares.heeded()[0].own_goal
        };
        assert!(makes_goal(0.0) && makes_goal(50.0));
        assert!(!makes_goal(51.0));
    }
}

#[test]
fn it_attacks_even_an_enemy_it_would_rather_leave_alone() {
    let mut w = testing::skirmish();
    rated_halves(&mut w);
    let mut ego = mood();
    likes(&mut ego, "squad", -1000.0);
    ego.goal_engine.offensive_cv.min_cv_to_assign = 1.0;
    let orders = planner(vec![ego]).thought(&w, 1);
    let onto = Command::MoveOnto {
        organization: 0,
        piece: crate::Piece::Organization(1),
    };
    assert!(orders.contains(&onto), "{orders:?}");
}

#[test]
fn it_attacks_an_enemy_its_ally_flares() {
    let mut w = with_flares(testing::skirmish());
    rated_halves(&mut w);
    let mut ego = mood();
    ego.goal_engine.offensive_cv.min_cv_to_assign = 1.0;
    let enemy = Piece::Organization(1);
    let onto = Command::MoveOnto {
        organization: 0,
        piece: enemy,
    };
    let serves_it = |p: &Planner| p.serving_of(0) == Some(&Key::AttackThing(enemy));
    // Unasked, it only attacks the region the enemy's in.
    let mut p = planner(vec![ego.clone()]);
    p.thought(&w, 1);
    assert!(!serves_it(&p));
    let mut p = planner(vec![ego]);
    let on = crate::FlareAim::Thing(crate::Piece::Organization(1));
    w.apply(3, flare("team_attack", Some(1), on)).unwrap();
    let orders = p.thought(&w, 1);
    assert!(serves_it(&p));
    assert!(orders.contains(&onto), "{orders:?}");
    let attacks = |o: &Command| matches!(o, Command::Attack { .. });
    assert!(!orders.iter().any(attacks), "{orders:?}");
}

/// An attack flare on `on` it placed for itself, lasting until `ends`.
fn own_attack(w: &World, on: Piece, ends: f32) -> super::flares::Own {
    super::flares::Own {
        asks: super::flares::Asks::Attack,
        on: Some(on),
        at: w.middle(on),
        priority: 1000.0,
        additive: false,
        ends,
    }
}

// computer-players#thing-attack-goal
// computer-players#goal-places
#[test]
fn a_flared_thing_is_gone_onto_where_it_is_while_its_seen_or_remembered() {
    use super::planner::Approach;
    // Flared in the second strip, and now in the third.
    let mut w = strips(&[1, 2], &[(0, 5.0), (2, 9.0)]);
    let wide = w.pathing.size() / 4.0;
    w.add_buildings(&[testing::building(90, 2, [wide * 3.5, 20.0])]);
    let aim = |w: &World, piece: Piece| {
        let picture = super::picture::Picture::new(w, 1, &mut Vec::new());
        let mut p = planner(vec![mood()]);
        p.flares.put_heeded(vec![super::flares::Heeded {
            asks: super::flares::Asks::Attack,
            on: Some(piece),
            region: picture.region([wide * 1.5, 5.0]),
            priority: 1000.0,
            additive: false,
            own_goal: true,
            internal: false,
        }]);
        let goals = super::fighting::goals(&mut p, &picture);
        let goal = goals.into_iter().find(|g| g.key == Key::AttackThing(piece));
        let goal = goal.unwrap();
        match goal.work {
            Work::Force {
                region,
                to,
                approach,
                ..
            } => (region, to, approach, goal.priority > 0.0),
            work => panic!("{work:?}"),
        }
    };
    let [enemy, house] = [Piece::Organization(1), Piece::Building(0)];
    let [onto, onto_house] = [Approach::Onto(enemy), Approach::Onto(house)];
    let at_house = w.middle(house);
    assert_eq!(aim(&w, enemy), (2, w.centre(1), onto, true));
    assert_eq!(aim(&w, house), (3, at_house, onto_house, true));
    // Out of sight the goal's still there, but idle.
    let sight = data::Sight {
        range: 5.0,
        remote: 0.0,
    };
    w.rules.sights.insert(Id::from("squad"), sight);
    w.set_fog(data::FogSetting::Explored);
    w.tick();
    assert!(!w.sees_units(1)[1] && !w.sees_building(1, 0));
    assert_eq!(aim(&w, enemy), (2, w.centre(1), onto, false));
    // A building's remembered.
    let house_seen = crate::Picture {
        time: 0.0,
        template: Id::from("house"),
        owner: 2,
        health: 1.0,
        max_health: 1.0,
    };
    w.buildings[0].pictured.insert(1, house_seen);
    assert_eq!(aim(&w, house), (3, at_house, onto_house, true));
    w.buildings[0].pictured.clear();
    assert!(!aim(&w, house).3);
}

// computer-players#answering-bombardment
// computer-players#friendly-thing-attack-goal
#[test]
fn it_sends_units_onto_its_own_or_an_allys_gun_that_shelled_them() {
    for owner in [1, 3] {
        let mut w = testing::battle(
            &[1, owner],
            vec![
                testing::soldier(vec![testing::rifle(12.0, 10.0)]),
                testing::soldier(vec![testing::mortar(50.0)]),
            ],
            testing::at_war(),
        );
        testing::shift(&mut w, 1, [10.0, 60.0]);
        rated_halves(&mut w);
        let mut ego = mood();
        ego.goal_engine.offensive_cv.min_cv_to_assign = 1000.0;
        let mut p = planner(vec![ego]);
        let gun = Piece::Organization(1);
        let onto = |organization| Command::MoveOnto {
            organization,
            piece: gun,
        };
        let each = |orders: Vec<Command>| -> Vec<Command> {
            (orders.into_iter())
                .flat_map(|o| match o {
                    Command::Group { orders, .. } => orders,
                    o => vec![o],
                })
                .collect()
        };
        assert!(!each(p.thought(&w, 1)).contains(&onto(0)));
        w.time += 10.0;
        let shelling = crate::Target::Unit(w.organizations[1].units[0]);
        w.shell(Piece::Organization(0), shelling, 4.0);
        p.thought(&w, 1);
        assert_eq!(p.flares.own().len(), 1, "{owner}");
        w.time += 60.0;
        let given = p.thought(&w, 1);
        let orders = each(given.clone());
        assert_eq!(p.serving_of(0), Some(&Key::AttackThing(gun)), "{owner}");
        assert!(orders.contains(&onto(0)), "{owner}: {orders:?}");
        // Its own gun goes onto itself.
        assert_eq!(orders.contains(&onto(1)), owner == 1, "{orders:?}");
        // Reacting, nobody's set on it.
        let pursues = |o: &Command| matches!(o, Command::Pursue { .. });
        w.time += 2.0;
        assert!(!each(p.thought(&w, 1)).iter().any(pursues));
        for order in given {
            w.apply(1, order).unwrap();
        }
        let from = [0, 1].map(|u| w.units[u].position);
        testing::run(&mut w, 1.0);
        assert_eq!(w.units[1].position, from[1]);
        assert_ne!(w.units[0].position, from[0]);
    }
}

// computer-players#flared-thing-changes-sides
#[test]
fn a_flare_on_a_building_no_longer_an_enemys_counts_until_the_next_it_places() {
    let mut w = testing::with_buildings(
        testing::skirmish(),
        &[testing::building(50, 2, [60.0, 60.0])],
    );
    rated_halves(&mut w);
    let house = Piece::Building(0);
    let mut p = planner(vec![mood()]);
    p.flares.place(&w, 1, own_attack(&w, house, 90.0));
    w.buildings[0].owner = 3;
    let flared = |p: &mut Planner, w: &World| {
        let picture = super::picture::Picture::new(w, 1, &mut Vec::new());
        p.flares.heed(&picture, 0.0, 99999.0);
        let goals = super::fighting::goals(p, &picture);
        (goals.iter()).any(|g| g.key == Key::AttackThing(house) && g.priority > 0.0)
    };
    assert!(flared(&mut p, &w));
    let other = own_attack(&w, Piece::Organization(1), 10.0);
    p.flares.place(&w, 1, other);
    assert!(!flared(&mut p, &w));
}

// computer-players#attack-congruency
// computer-players#congruency-scope
#[test]
fn an_attack_on_a_thing_is_weighed_towards_where_it_stands_now() {
    let mut w = strips(&[1, 1, 2], &[(0, 40.0), (2, 40.0), (3, 40.0)]);
    let enemy = Piece::Organization(2);
    let mut ego = mood();
    ego.goal_engine.travel_time.travel_time_exponent = 0.0;
    let p = planner(vec![ego]);
    // The goals stay as made while the enemy stood past them both.
    let on = |key: Key| {
        let mut goal = fight(3, true, 1000.0, &w);
        if let Work::Force { approach, .. } = &mut goal.work {
            *approach = super::planner::Approach::Onto(enemy);
        }
        Goal { key, ..goal }
    };
    let goals = [on(Key::AttackThing(enemy)), on(Key::Attack(3))];
    let worths = |w: &World| {
        let mut memory = Vec::new();
        let picture = super::picture::Picture::new(w, 1, &mut memory);
        let set = [0, 1].map(Member::Organization);
        goals
            .clone()
            .map(|goal| super::choosing::worth_with(&p, &picture, vec![goal], 0, &set).round())
    };
    assert_eq!(worths(&w), [1000.0, 1000.0]);
    // Between them, they'd come at it from opposite sides.
    let [a, b] = [0, 1].map(|r| w.centre(r));
    testing::shift(&mut w, 2, [(a[0] + b[0]) / 2.0, a[1]]);
    assert_eq!(worths(&w), [600.0, 600.0]);
    // Dead, it's nowhere to come at, but its region still is.
    w.units[2].died = Some(0.0);
    w.units[0].position[1] = w.regions.regions[3].centre[1];
    let [thing, region] = worths(&w);
    assert_eq!(thing, 1000.0);
    assert!(region > 990.0, "{region}");
}

// computer-players#goal-places
#[test]
fn a_goal_on_a_thing_looked_at_between_plans_is_where_the_thing_has_gone() {
    let mut w = strips(&[1, 2], &[(0, 5.0), (1, 5.0)]);
    let goal = on_the_enemy(1000.0, &w);
    let key = goal.key.clone();
    let mut p = serving(&[0], key.clone());
    chooses(&mut p, &w, vec![goal]);
    p.carry(key.clone());
    p.refresh_strength(&w, 1);
    let from = |w: &World| {
        let picture = p.picture_between(w, 1).unwrap();
        let recalls = super::choosing::recalls(&p, &picture, &[key.clone()].into());
        recalls[0].from
    };
    let centre = |g: usize| Some(w.regions.regions[g].centre);
    let (first, then) = (centre(1), centre(3));
    assert_eq!(from(&w), first);
    let last = w.pathing.size() * 0.875;
    testing::shift(&mut w, 1, [last, 5.0]);
    assert_eq!(from(&w), then);
}

#[test]
fn a_flare_a_trigger_placed_is_heeded_below_a_persons() {
    let mut w = allies();
    let place = crate::FlareAim::Place([60.0, 20.0]);
    assert!(w.flare_by_trigger(3, &"defend_location_flare".into(), place, 300.0));
    w.apply(
        3,
        flare("team_defend", None, crate::FlareAim::Place([20.0, 20.0])),
    )
    .unwrap();
    let picture = super::picture::Picture::new(&w, 1, &mut Vec::new());
    let heeded = super::flares::heeded(&picture, 0.0, 99999.0, &Default::default());
    let priorities: Vec<f32> = heeded.iter().map(|f| f.priority).collect();
    assert_eq!(priorities, [20000.0, 99999.0]);
}

#[test]
fn it_heeds_its_own_sides_flares_for_all_allies_but_not_for_one() {
    let at = [60.0, 20.0];
    let guards = |to: Option<u32>| {
        let mut w = allies();
        w.apply(1, flare("team_defend", to, crate::FlareAim::Place(at)))
            .unwrap();
        let orders = planner(vec![mood()]).thought(&w, 1);
        orders.contains(&guard_centre(&w, 0, at))
    };
    assert!(guards(None));
    assert!(!guards(Some(3)));
}

#[test]
fn a_computer_player_that_begins_later_makes_no_goal_for_a_unit_flared_before() {
    let mut w = allies();
    w.units[1].position = [60.0, 20.0];
    let piece = crate::Piece::Organization(1);
    w.apply(3, flare("team_defend", None, crate::FlareAim::Thing(piece)))
        .unwrap();
    w.time += 10.0;
    let orders = planner(vec![mood()]).thought(&w, 1);
    assert!(
        !orders.contains(&Command::GuardPiece {
            organization: 0,
            piece,
        }),
        "{orders:?}"
    );
}

#[test]
fn it_explores_where_an_enemy_building_it_has_never_seen_stands() {
    let mut w = testing::with_buildings(allies(), &[testing::building(50, 2, [60.0, 60.0])]);
    let sight = data::Sight {
        range: 15.0,
        remote: 0.0,
    };
    w.rules.sights.insert(Id::from("squad"), sight);
    w.set_fog(data::FogSetting::Full);
    w.tick();
    let mut ego = mood();
    let deep = &mut ego.goal_engine.exploration.deep_goals;
    deep.num_goals = 1;
    deep.percent_to_count_region_explored = 0.01;
    // Only intuition makes candidates, with the fog weighing nothing.
    (
        deep.num_random_candidates,
        deep.black_fog_priority,
        deep.grey_fog_priority,
    ) = (0, 0.0, 0.0);
    (
        deep.intuition_region_bonus,
        deep.intuition_count_other_buildings,
    ) = (200.0, true);
    scouts(&mut ego, "squad", 500.0);
    let mut p = planner(vec![ego.clone()]);
    p.thought(&w, 1);
    assert_eq!(p.fighting.exploring(Key::Explore(0)), Some(1));
    // Counting none of it, it has nowhere to go.
    ego.goal_engine
        .exploration
        .deep_goals
        .intuition_count_other_buildings = false;
    let mut p = planner(vec![ego]);
    p.thought(&w, 1);
    assert_eq!(p.fighting.exploring(Key::Explore(0)), None);
}

#[test]
fn the_island_counts_as_explored_by_the_share_of_each_region_seen() {
    let mut w = allies();
    let sight = data::Sight {
        range: 15.0,
        remote: 0.0,
    };
    w.rules.sights.insert(Id::from("squad"), sight);
    w.set_fog(data::FogSetting::Full);
    w.tick();
    let island = w.regions.main_island().to_vec();
    let shares = |w: &World, player| {
        let picture = super::picture::Picture::new(w, player, &mut Vec::new());
        let shares = super::fighting::explored_shares(&picture, &island);
        island
            .iter()
            .map(|&r| shares[r].unwrap())
            .collect::<Vec<_>>()
    };
    let seen = shares(&w, 1);
    assert!(seen.iter().all(|&s| s < 1.0), "{seen:?}");
    // Its ally's ground isn't its own: player 3 sees what player 1 does
    // only through sharing.
    assert_ne!(shares(&w, 3), seen);
    // Under the Explored setting all of it counts from the start.
    w.set_fog(data::FogSetting::Explored);
    w.tick();
    assert!(shares(&w, 1).iter().all(|&s| s == 1.0));
}

/// A mood that times regions for `deep` and `air` recon goals.
fn timing_mood(deep: bool, air: bool) -> Ego {
    let mut ego = mood();
    let exploration = &mut ego.goal_engine.exploration;
    exploration.deep_goals.use_time_since_last_scouted = deep;
    exploration.air_recon_goals.use_time_since_last_scouted = air;
    ego
}

// computer-players#explore-time-since-scouted
#[test]
fn a_region_is_timed_from_when_its_side_last_saw_it_between_plans_too() {
    let mut w = allies();
    w.set_fog(data::FogSetting::Full);
    w.time = 100.0;
    let far = w.regions.at([60.0, 60.0]).unwrap();
    let mut p = planner(vec![timing_mood(true, false)]);
    p.thought(&w, 1);
    assert_eq!(p.operations.explored_at(far), Some(0.0));
    // Seen for a moment, well before its next plan.
    w.time = 101.0;
    w.fog.see(1, [60.0, 60.0], 40.0);
    p.thought(&w, 1);
    w.set_fog(data::FogSetting::Full);
    w.time = 102.0;
    p.thought(&w, 1);
    assert_eq!(p.operations.explored_at(far), Some(101.0));
    // Seen by its ally alone, it isn't seen by its side.
    w.fog.see(3, [60.0, 60.0], 40.0);
    assert_eq!(w.seen(1, [60.0, 60.0]), crate::Seen::Visible);
    p.thought(&w, 1);
    assert_eq!(p.operations.explored_at(far), Some(101.0));
}

#[test]
fn regions_are_timed_for_whichever_goals_go_by_it() {
    let mut w = allies();
    w.set_fog(data::FogSetting::None);
    w.time = 100.0;
    let timed = |deep, air| {
        let mut p = planner(vec![timing_mood(deep, air)]);
        p.thought(&w, 1);
        p.operations.explored_at(0)
    };
    assert_eq!(timed(true, false), Some(100.0));
    assert_eq!(timed(false, true), Some(100.0));
    assert_eq!(timed(false, false), None);
}

#[test]
fn an_explore_flare_draws_its_explorer() {
    let mut w = allies();
    let sight = data::Sight {
        range: 15.0,
        remote: 0.0,
    };
    w.rules.sights.insert(Id::from("squad"), sight);
    w.set_fog(data::FogSetting::Full);
    w.tick();
    w.rules.flares.insert(
        "explore_flare".into(),
        data::Flare {
            command: "explore".into(),
            on_thing: false,
            duration: 180.0,
            offset: [0.0, 0.0, 7.0],
            all_allies: [1.0; 3],
        },
    );
    let mut ego = mood();
    let deep = &mut ego.goal_engine.exploration.deep_goals;
    (deep.num_goals, deep.flare_region_bonus) = (1, 1000.0);
    // Its half counts as explored with what little its units see of it.
    deep.percent_to_count_region_explored = 0.01;
    scouts(&mut ego, "squad", 500.0);
    // Without it, the unexplored half draws it.
    let mut p = planner(vec![ego.clone()]);
    p.thought(&w, 1);
    assert_eq!(p.fighting.exploring(Key::Explore(0)), Some(1));
    let here = w.centre(0);
    w.apply(3, flare("team_explore", None, crate::FlareAim::Place(here)))
        .unwrap();
    let mut p = planner(vec![ego]);
    p.thought(&w, 1);
    assert_eq!(p.fighting.exploring(Key::Explore(0)), Some(0));
}

/// [`allies`] with fog, its riflemen seeing 15 around them.
fn fogged_allies() -> World {
    let mut w = allies();
    let sight = data::Sight {
        range: 15.0,
        remote: 0.0,
    };
    w.rules.sights.insert(Id::from("squad"), sight);
    w.set_fog(data::FogSetting::Full);
    w.tick();
    w
}

/// A mood with one deep explore goal, drawn to the unexplored half of
/// [`fogged_allies`].
fn exploring_mood() -> Ego {
    let mut ego = mood();
    let deep = &mut ego.goal_engine.exploration.deep_goals;
    deep.num_goals = 1;
    deep.percent_to_count_region_explored = 0.01;
    ego
}

/// Whether `orders` send player 1's rifleman exploring.
fn explores(orders: &[Command]) -> bool {
    (orders.iter()).any(|c| {
        matches!(
            c,
            Command::Explore {
                organization: 0,
                ..
            }
        )
    })
}

#[test]
fn an_explore_goal_takes_a_unit_that_moves_and_sees() {
    let ego = exploring_mood();
    let mut p = planner(vec![ego.clone()]);
    assert!(explores(&p.thought(&fogged_allies(), 1)));
    assert_eq!(p.fighting.exploring(Key::Explore(0)), Some(1));
    assert_eq!(p.served(Member::Organization(0)), Some(&Key::Explore(0)));
    // Seeing nothing, it's worth nothing to the goal, which has nowhere
    // to go.
    let mut w = fogged_allies();
    w.rules.sights.remove(&Id::from("squad"));
    let mut p = planner(vec![ego.clone()]);
    assert!(!explores(&p.thought(&w, 1)));
    assert_eq!(p.fighting.exploring(Key::Explore(0)), None);
    assert!(!p.carried_out(&Key::Explore(0)));
    // Nor is one its preferences are set against.
    let mut against = ego;
    scouts(&mut against, "squad", -5000.0);
    let mut p = planner(vec![against]);
    assert!(!explores(&p.thought(&fogged_allies(), 1)));
}

// computer-players#explore-orders
#[test]
fn an_explorer_kept_is_sent_on_at_every_plan() {
    let mut w = fogged_allies();
    let mut p = planner(vec![exploring_mood()]);
    let sent = Command::Explore {
        organization: 0,
        to: w.regions.regions[1].centre,
    };
    assert!(p.thought(&w, 1).contains(&sent));
    w.apply(1, sent.clone()).unwrap();
    // Already on its way there, it's sent again.
    w.time += 30.0;
    let orders = p.thought(&w, 1);
    assert_eq!(p.served(Member::Organization(0)), Some(&Key::Explore(0)));
    assert!(orders.contains(&sent), "{orders:?}");
}

// computer-players#explore-worth
#[test]
fn an_explorer_counts_by_its_speed_and_sight_as_they_are_now() {
    // Its preference outweighs what its own speed or sight is worth by a
    // little, which a property's effect on either makes up.
    let taken = |by_speed: bool, effect: Option<data::CombatEffect>| {
        let mut w = fogged_allies();
        if let Some(effect) = effect {
            for template in ["squad", "soldier"] {
                w.rules.kinds.insert(template.into(), kind(&["keen"]));
            }
            w.rules.combat_effects.insert("keen".into(), effect);
        }
        let mut ego = exploring_mood();
        let deep = &mut ego.goal_engine.exploration.deep_goals;
        // Its priority doesn't slide as the map is explored.
        deep.min_priority = deep.base_priority;
        let own;
        (own, deep.move_rate_mult, deep.sight_mult) = match by_speed {
            true => (w.organizations[0].speed, 1.0, 0.0),
            false => (15.0, 0.0, 1.0),
        };
        deep.cv_mult = 0.0;
        let priority = deep.base_priority;
        scouts(&mut ego, "squad", -priority - own - 1.0);
        explores(&planner(vec![ego]).thought(&w, 1))
    };
    let faster = data::CombatEffect {
        speed: 1.0,
        ..Default::default()
    };
    let sharper = data::CombatEffect {
        sight: 12.0,
        ..Default::default()
    };
    assert!(!taken(true, None));
    assert!(taken(true, Some(faster)));
    assert!(!taken(false, None));
    assert!(taken(false, Some(sharper)));
}

// computer-players#explorer-choice
#[test]
fn only_an_explore_flare_has_a_truck_explore() {
    let mut w = fogged_allies();
    // Its rifleman sees nothing, so only the truck could go.
    let sight = w.rules.sights.remove(&Id::from("squad")).unwrap();
    w.rules.sights.insert(Id::from("truck"), sight);
    let t = testing::numbered_truck(&mut w, 40, 1, [20.0, 40.0]);
    assert!(w.lone(t));
    w.rules.flares.insert(
        "explore_flare".into(),
        data::Flare {
            command: "explore".into(),
            on_thing: false,
            duration: 180.0,
            offset: [0.0, 0.0, 7.0],
            all_allies: [99999.0; 3],
        },
    );
    let mut ego = exploring_mood();
    scouts(&mut ego, "truck", -5000.0);
    let truck = Member::Organization(t);
    let mut p = planner(vec![ego.clone()]);
    p.thought(&w, 1);
    assert_ne!(p.served(truck), Some(&Key::Explore(0)));
    let here = w.centre(0);
    w.apply(3, flare("team_explore", None, crate::FlareAim::Place(here)))
        .unwrap();
    let mut p = planner(vec![ego]);
    let orders = p.thought(&w, 1);
    assert_eq!(p.served(truck), Some(&Key::Explore(0)));
    // The goal holds it, but it refuses the order once that goes out.
    let explore = |c: &&Command| matches!(c, Command::Explore { .. });
    let order = orders.iter().find(explore).unwrap();
    assert!(w.check(1, order).is_err());
}

// computer-players#explore-region-candidates
#[test]
fn neutral_buildings_draw_no_explorers_but_settlements_unseen_do() {
    // Whether `owner`'s building at 60,60 draws its explorer.
    let drawn = |owner: u32, settlement: bool, remembered: bool| {
        let mut w =
            testing::with_buildings(allies(), &[testing::building(50, owner, [60.0, 60.0])]);
        let sight = data::Sight {
            range: 15.0,
            remote: 0.0,
        };
        w.rules.sights.insert(Id::from("squad"), sight);
        if settlement {
            w.settlements.push(map::Settlement {
                id: 60,
                template: Id::from("settlement"),
                owner,
                centre: 50,
                structures: Vec::new(),
                walls: Vec::new(),
                layout: None,
            });
        }
        // The whole map starts explored, but no building's been seen.
        w.set_fog(data::FogSetting::Explored);
        w.tick();
        if remembered {
            remembers(&mut w, 0);
        }
        let mut ego = mood();
        let deep = &mut ego.goal_engine.exploration.deep_goals;
        deep.num_goals = 1;
        // Its priority doesn't slide with the whole map explored.
        deep.min_priority = deep.base_priority;
        // Only intuition makes candidates, with the fog and how lately they
        // were scouted weighing nothing.
        (deep.use_time_since_last_scouted, deep.actor_region_bonus) = (false, 0.0);
        (
            deep.num_random_candidates,
            deep.black_fog_priority,
            deep.grey_fog_priority,
        ) = (0, 0.0, 0.0);
        (
            deep.intuition_region_bonus,
            deep.intuition_count_other_buildings,
            deep.intuition_count_settlements,
        ) = (200.0, true, true);
        scouts(&mut ego, "squad", 500.0);
        let mut p = planner(vec![ego]);
        p.thought(&w, 1);
        p.fighting.exploring(Key::Explore(0)) == Some(1)
    };
    assert!(drawn(2, false, false));
    assert!(!drawn(2, false, true));
    assert!(!drawn(0, false, false));
    assert!(drawn(0, true, false));
    assert!(!drawn(0, true, true));
}

#[test]
fn a_change_of_mood_lets_its_explorers_go() {
    let w = fogged_allies();
    // Its new mood counts nothing of the rifleman, and its preferences take
    // off the goal's priority, so only keeping it from last think would
    // have it explore.
    let mut kept = exploring_mood();
    kept.ids = Some(Id::from("kept"));
    let deep = &mut kept.goal_engine.exploration.deep_goals;
    (deep.move_rate_mult, deep.sight_mult, deep.cv_mult) = (0.0, 0.0, 0.0);
    // Its priority doesn't slide as the map is explored.
    deep.min_priority = deep.base_priority;
    let priority = deep.base_priority;
    scouts(&mut kept, "squad", -priority);
    let held = |moods: Vec<Ego>| {
        let mut p = planner(moods);
        p.serve(Member::Organization(0), Key::Explore(0));
        p.carry(Key::Explore(0));
        p
    };
    let mut p = held(vec![kept.clone()]);
    assert!(explores(&p.thought(&w, 1)));
    // Its first mood never fits, so it changes at once.
    let mut left = mood();
    left.ids = Some(Id::from("left"));
    (left.filters.item).push(rate_filter("money", f32::MAX, f32::MAX));
    let mut p = held(vec![left, kept]);
    assert!(!explores(&p.thought(&w, 1)));
    assert_eq!(p.mood(), Some(&Id::from("kept")));
    assert_eq!(p.served(Member::Organization(0)), None);
}

#[test]
fn it_goes_to_defend_its_building_when_an_enemy_hits_it() {
    let mut w = testing::with_buildings(allies(), &[testing::building(9, 1, [60.0, 60.0])]);
    let mut p = planner(vec![mood()]);
    let centre = guard_centre(&w, 0, [60.0, 60.0]);
    let orders = p.thought(&w, 1);
    assert!(!orders.contains(&centre), "{orders:?}");
    w.time += 60.0;
    w.buildings[0].struck = Some(testing::struck(2, None, w.time));
    let orders = p.thought(&w, 1);
    // Worth nothing itself, it isn't what's guarded.
    assert!(orders.contains(&centre), "{orders:?}");
}

#[test]
fn its_allies_strength_is_pictured_apart_from_its_own() {
    let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
    let w = allies();
    let p = super::picture::Picture::new(&w, 1, &mut Vec::new());
    let region = p.region_of(0).unwrap();
    assert!(p.allied[region] > 0.0);
    assert!(near(p.owned[region] + p.allied[region], p.friendly[region]));
    assert_eq!(
        (p.owned_static[region], p.allied_static[region]),
        (0.0, 0.0)
    );
    // A regiment that can't move counts as its side's buildings do.
    let mut w = allies();
    (w.units[0].speed_max, w.units[1].speed_max) = (0.0, 0.0);
    let p = super::picture::Picture::new(&w, 1, &mut Vec::new());
    assert!(p.allied_static[region] > 0.0 && p.owned_static[region] > 0.0);
    assert_eq!(
        (p.allied[region], p.owned_static[region]),
        (0.0, p.owned[region])
    );
    let friendly = p.friendly_static[region];
    assert!(near(p.owned[region] + p.allied_static[region], friendly));
}

#[test]
fn a_regions_fight_counts_its_allies_strength_and_a_things_none() {
    let mut w = allies();
    w.units[0].speed_max = 0.0;
    let p = super::picture::Picture::new(&w, 1, &mut Vec::new());
    let region = p.region_of(0).unwrap();
    let (own, mobile) = (p.owned_static[region], p.allied[region]);
    assert!(own > 0.0 && mobile > 0.0);
    let wanted = |attack: bool, thing: bool, count_static_cv: bool| {
        let mut ego = mood();
        ego.goal_engine.defensive_cv.count_static_cv = count_static_cv;
        let w = super::fighting::wanted(&ego, &p, region, attack, thing, 0.0);
        (w.given, w.allied)
    };
    assert_eq!(wanted(true, false, true), (0.0, mobile));
    assert_eq!(wanted(false, false, true), (own, mobile));
    assert_eq!(wanted(false, false, false), (0.0, mobile));
    // A thing's goal counts no allies, and its own buildings always.
    assert_eq!(wanted(true, true, true), (0.0, 0.0));
    assert_eq!(wanted(false, true, false), (own, 0.0));
    // An ally's buildings count towards a defence alone.
    let mut w = allies();
    w.units[1].speed_max = 0.0;
    let p = super::picture::Picture::new(&w, 1, &mut Vec::new());
    let fixed = p.allied_static[region];
    assert!(fixed > 0.0);
    let allied = |attack| super::fighting::wanted(&mood(), &p, region, attack, false, 0.0).allied;
    assert_eq!((allied(true), allied(false)), (0.0, fixed));
}

#[test]
fn it_defends_its_allys_building_for_less() {
    let w = testing::with_buildings(allies(), &[testing::building(9, 3, [60.0, 60.0])]);
    let sent = |multiplier: f32| {
        let mut ego = likes_houses();
        ego.goal_engine
            .combat
            .teamwork
            .defend_friendly_kingdom_actor_multiplier = multiplier;
        let guard = Command::GuardPiece {
            organization: 0,
            piece: Piece::Building(0),
        };
        planner(vec![ego]).thought(&w, 1).contains(&guard)
    };
    assert!(sent(0.2));
    assert!(!sent(0.0));
}

#[test]
fn an_attack_flare_on_a_target_draws_its_air_attack() {
    use crate::Piece;
    let mut w = with_flares(airfield(60.0));
    // One bomber left, so one attack.
    w.buildings[1].airbase.hangar[1].health = 0.0;
    let mut other = w.buildings[2].clone();
    other.position = [80.0, 90.0];
    w.buildings.push(other);
    let struck = |w: &World| -> Vec<Option<Piece>> {
        let orders = planner(vec![likes_houses()]).thought(w, 1);
        (air_attacks(&orders).into_iter())
            .map(|c| match c {
                Command::AirAttack { on, .. } => *on,
                _ => unreachable!(),
            })
            .collect()
    };
    for b in [2, 3] {
        let mut w = w.clone();
        let on = crate::FlareAim::Thing(Piece::Building(b));
        w.apply(1, flare("team_attack", None, on)).unwrap();
        assert_eq!(struck(&w), [Some(Piece::Building(b))]);
    }
}

#[test]
fn an_attack_flare_doesnt_make_an_air_attack_of_a_target_worth_none() {
    use crate::Piece;
    // Whole, alone and in no region it attacks.
    let mut w = with_flares(airfield(100.0));
    let on = crate::FlareAim::Thing(Piece::Building(2));
    w.apply(1, flare("team_attack", None, on)).unwrap();
    let orders = planner(vec![likes_houses()]).thought(&w, 1);
    assert!(air_attacks(&orders).is_empty(), "{orders:?}");
}

#[test]
fn an_attack_flare_on_a_building_has_it_bombarded() {
    use crate::{Piece, Shelled};
    let mut w = with_flares(mortar_and_house(50.0));
    w.buildings[0].position = [50.0, 10.0];
    let mut ego = likes_houses();
    ego.goal_engine.combat.attack_commit_distance = 0;
    // Out of any fight, the house isn't worth shelling.
    ego.goal_engine
        .combat
        .bombardement
        .unengaged_target_multiplier = 0.0;
    let shell = Command::Bombard {
        organization: 0,
        target: Shelled::Thing(Piece::Building(0)),
    };
    let orders = planner(vec![ego.clone()]).thought(&w, 1);
    assert!(bombards(&orders).is_empty(), "{orders:?}");
    let on = crate::FlareAim::Thing(Piece::Building(0));
    w.apply(1, flare("team_attack", None, on)).unwrap();
    let orders = planner(vec![ego]).thought(&w, 1);
    assert_eq!(bombards(&orders), [&shell], "{orders:?}");
}

/// A mood that drops recover goals below 1000 before weighing them.
fn recovers_only_above_1000() -> Ego {
    let mut ego = mood();
    ego.goal_engine.goal_priority.push(GoalPriority {
        goal_ids: Some(Id::from("RECOVER")),
        minimum: 1000.0,
        ..Default::default()
    });
    ego
}

/// [`testing::division`] with player 1's second regiment out of supply
/// at `health` of its whole, its supply laid.
fn hurt(health: f32) -> World {
    let mut w = testing::division();
    rated_halves(&mut w);
    let c = 1;
    for u in w.organizations[c].units.clone() {
        w.units[u].position = [70.0, 70.0];
        w.units[u].health = health * w.max_health(u);
    }
    w.organizations[c].position = [70.0, 70.0];
    testing::run(&mut w, 1.0);
    w
}

/// [`hurt`], its regiment flared by its side for building.
fn hurt_and_flared(health: f32) -> World {
    let mut w = with_flares(hurt(health));
    let on = crate::FlareAim::Thing(crate::Piece::Organization(1));
    w.apply(1, flare("team_build", None, on)).unwrap();
    w
}

fn runs(orders: &[Command], r: usize) -> bool {
    (orders.iter()).any(|o| matches!(*o, Command::Run { organization, .. } if organization == r))
}

#[test]
fn a_build_flare_on_a_hurt_unit_sends_it_to_recover() {
    let w = hurt_and_flared(0.3);
    let mut unflared = w.clone();
    unflared.flares.clear();
    let orders = planner(vec![recovers_only_above_1000()]).thought(&unflared, 1);
    assert!(!runs(&orders, 1), "{orders:?}");
    let orders = planner(vec![recovers_only_above_1000()]).thought(&w, 1);
    assert!(runs(&orders, 1), "{orders:?}");
}

#[test]
fn a_unit_wont_recover_inside_an_enemys_guard_zone() {
    let mut w = hurt_and_flared(0.3);
    w.sides = testing::at_war();
    w.add_buildings(&[testing::building(90, 2, [90.0, 90.0])]);
    let orders = planner(vec![recovers_only_above_1000()]).thought(&w, 1);
    assert!(runs(&orders, 1), "{orders:?}");
    // Its guard zone over the whole map leaves it nowhere.
    let template = w.buildings.last().unwrap().template.clone();
    w.rules.guard_zones.insert(template, 1000.0);
    let orders = planner(vec![recovers_only_above_1000()]).thought(&w, 1);
    assert!(!runs(&orders, 1), "{orders:?}");
}

// computer-players#recover-worth
#[test]
fn a_hurt_unit_no_goal_takes_isnt_sent_to_recover() {
    let mut w = hurt_and_flared(0.3);
    w.rules.combat_profiles.clear();
    assert_eq!(w.full_value(1), 0.0);
    let mut p = planner(vec![recovers_only_above_1000()]);
    let orders = p.thought(&w, 1);
    assert_eq!(p.serving_of(1), None);
    assert!(!runs(&orders, 1), "{orders:?}");
}

// computer-players#recover-priority
#[test]
fn a_hurt_supply_truck_is_unpacked_all_the_same() {
    let mut w = with_flares(hurt(1.0));
    let truck = testing::owned_truck(&mut w, 1, [70.0, 70.0]);
    for u in w.organizations[truck].units.clone() {
        w.units[u].health = 0.3 * w.max_health(u);
    }
    let on = crate::FlareAim::Thing(crate::Piece::Organization(truck));
    w.apply(1, flare("team_build", None, on)).unwrap();
    let mut p = planner(vec![recovers_only_above_1000()]);
    let orders = p.thought(&w, 1);
    assert_eq!(p.serving_of(truck), Some(&Key::Unpack(truck)));
    assert!(!p.fighting.retreating(truck));
    let unpacks =
        |o: &Command| matches!(*o, Command::Unpack { organization, .. } if organization == truck);
    assert!(orders.iter().any(unpacks), "{orders:?}");
}

#[test]
fn ships_never_go_to_recover() {
    let mut w = hurt_and_flared(0.3);
    for u in w.organizations[1].units.clone() {
        w.units[u].domain = map::Domain::Naval;
    }
    let orders = planner(vec![recovers_only_above_1000()]).thought(&w, 1);
    assert!(!runs(&orders, 1), "{orders:?}");
}

#[test]
fn a_build_flare_alone_gives_no_recover_goal() {
    // Hurt, but not enough to want to recover.
    let w = hurt_and_flared(0.6);
    assert_eq!(w.flares.len(), 1);
    let orders = planner(vec![mood()]).thought(&w, 1);
    assert!(!runs(&orders, 1), "{orders:?}");
}

/// Player 1's engineer of [`crate::construction::tests::engineers`],
/// with a house of its own beside it, in halves of the map.
fn builder() -> World {
    let mut w = with_flares(crate::construction::tests::engineers());
    w.add_buildings(&[testing::building(9, 1, [15.0, 15.0])]);
    halves(&mut w);
    w
}

fn builds(orders: &[Command]) -> bool {
    (orders.iter()).any(|o| matches!(o, Command::Build { .. }))
}

#[test]
fn a_build_flare_on_a_place_raises_building_in_its_region() {
    let w = builder();
    let mut ego = mood();
    likes(&mut ego, "bunker", 100.0);
    ego.goal_engine.goal_priority.push(GoalPriority {
        goal_ids: Some(Id::from("CONSTRUCT")),
        minimum: 1000.0,
        ..Default::default()
    });
    let orders = planner(vec![ego.clone()]).thought(&w, 1);
    assert!(!builds(&orders), "{orders:?}");
    for flared in [[60.0, 20.0], [20.0, 20.0]] {
        let mut w = w.clone();
        w.apply(1, flare("team_build", None, crate::FlareAim::Place(flared)))
            .unwrap();
        let orders = planner(vec![ego.clone()]).thought(&w, 1);
        let at = built_at(&orders).expect("it builds");
        assert_eq!(w.regions.at(at), w.regions.at(flared), "{orders:?}");
    }
}

/// Where `orders` have something built.
fn built_at(orders: &[Command]) -> Option<[f32; 2]> {
    (orders.iter()).find_map(|o| match *o {
        Command::Build { at, .. } => Some(at),
        _ => None,
    })
}

#[test]
fn it_keeps_its_building_spots_out_of_enemy_guard_zones() {
    let mut w = builder();
    let ego = likes_bunkers();
    let first = built_at(&planner(vec![ego.clone()]).thought(&w, 1)).expect("it builds");
    // An enemy that keeps a guard zone round where it would have built.
    let template = w.units[1].template.clone();
    w.rules.guard_zones.insert(template.clone(), 2.0);
    w.units[1].position = first;
    crate::testing::put_organization(&mut w, 1, first);
    let at = built_at(&planner(vec![ego.clone()]).thought(&w, 1)).expect("it builds");
    // Its padded footprint clear of the zone, not just its centre.
    let bunker = &w.rules.buildable[&Id::from("bunker")];
    let shape = bunker
        .obstacle
        .as_ref()
        .map_or(data::Shape::Point, |o| o.shape);
    let room = map::Obstacle::new(at, [0.0, 1.0], shape.padded(w.rules.building_padding));
    let zone = map::Obstacle::new(first, room.facing, data::Shape::Circle { radius: 2.0 });
    assert!(crate::distance(at, first) > 2.0, "{at:?}");
    assert!(!room.overlaps(&zone), "{at:?} {room:?}");
    // One reaching over the whole region leaves it nowhere to build.
    w.rules.guard_zones.insert(template, 1000.0);
    assert!(!builds(&planner(vec![ego]).thought(&w, 1)));
}

#[test]
fn it_builds_wherever_its_units_are_when_it_builds_in_all_regions() {
    let mut w = with_flares(crate::construction::tests::engineers());
    halves(&mut w);
    let here = crate::FlareAim::Place([20.0, 20.0]);
    w.apply(1, flare("team_build", None, here)).unwrap();
    let mut ego = mood();
    likes(&mut ego, "bunker", 100.0);
    ego.goal_engine.goal_priority.push(GoalPriority {
        goal_ids: Some(Id::from("CONSTRUCT")),
        minimum: 1000.0,
        ..Default::default()
    });
    let orders = planner(vec![ego.clone()]).thought(&w, 1);
    assert!(builds(&orders), "{orders:?}");
    // Otherwise only where it has something to defend.
    ego.goal_engine.construction.construct_in_all_regions = false;
    let orders = planner(vec![ego]).thought(&w, 1);
    assert!(!builds(&orders), "{orders:?}");
}

// computer-players#construct-region-things
#[test]
fn it_builds_only_where_it_has_something_to_defend() {
    type Change<'a> = &'a dyn Fn(&mut World);
    let mut ego = likes_bunkers();
    let construction = &mut ego.goal_engine.construction;
    construction.construct_in_all_regions = false;
    construction.construct_to_defend_cities = true;
    construction.construct_to_defend_recruiters = true;
    construction.construct_to_defend_research = true;
    let built = |change: Change| {
        let mut w = builder();
        change(&mut w);
        builds(&planner(vec![ego.clone()]).thought(&w, 1))
    };
    let city = |w: &mut World| w.buildings[0].zone = Some(10.0);
    let recruiter = |w: &mut World| {
        let list = vec![Id::from("soldier")];
        w.rules.recruit_lists.insert(Id::from("house"), list);
    };
    let researcher = |w: &mut World| {
        w.rules.research_lists.insert(Id::from("house"), Vec::new());
    };
    // A town's other buildings have the component, but no zone.
    assert!(!built(&|w| give_component(w, "house", "City")));
    let kinds: [(Change, bool); 3] = [(&city, true), (&recruiter, false), (&researcher, false)];
    let now = Some((0.0, 10.0));
    let states: [&dyn Fn(&mut crate::Building); 3] =
        [&|b| b.constructing = true, &|b| b.packing = now, &|b| {
            b.unpacking = now
        }];
    for (kind, (thing, unfinished)) in kinds.into_iter().enumerate() {
        assert!(built(thing), "{kind}");
        // Only a city counts whatever its state.
        for (i, state) in states.iter().enumerate() {
            let counts = built(&|w| {
                thing(w);
                state(&mut w.buildings[0]);
            });
            assert_eq!(counts, unfinished, "{kind} {i}");
        }
        let enemys = built(&|w| {
            thing(w);
            w.buildings[0].owner = 2;
        });
        assert!(!enemys, "{kind}");
        // Nor does a regiment's member count.
        let member = built(&|w| {
            thing(w);
            testing::stored_hq(w);
        });
        assert!(!member, "{kind}");
    }
    assert!(built(&|w| {
        city(w);
        w.buildings[0].state = crate::State::Disabled;
    }));
}

/// Player 1's rifleman and player 2's at either end of a row of three
/// regions along x, with player 2's house worth fighting at `house`, as
/// shares of the map's side.
fn way_past(house: Option<[f32; 2]>) -> World {
    let fighters = (0..2)
        .map(|_| testing::soldier(vec![testing::rifle(12.0, 10.0)]))
        .collect();
    let mut w = testing::battle(&[1, 2], fighters, testing::at_war());
    let side = w.pathing.size();
    let on = |[x, y]: [f32; 2]| [x * side, y * side];
    for (r, at) in [(0, [0.15, 0.5]), (1, [0.85, 0.5])] {
        let u = w.organizations[r].units[0];
        w.units[u].position = on(at);
        w.organizations[r].position = on(at);
    }
    if let Some(at) = house {
        w.add_buildings(&[testing::building(9, 2, on(at))]);
        rate(&mut w, "house", 50.0);
    }
    let third = side / 3.0;
    let at = |i: usize| Region {
        centre: [third * (i as f32 + 0.5), side / 2.0],
        neighbours: [i.checked_sub(1), Some(i + 1).filter(|&n| n < 3)]
            .into_iter()
            .flatten()
            .map(|n| (n, third))
            .collect(),
        island: None,
    };
    w.regions = Arc::new(Regions::laid_out(&w.pathing, (0..3).map(at).collect()));
    rate(&mut w, "soldier", 50.0);
    w
}

#[test]
fn an_enemy_building_on_the_way_keeps_a_unit_off_an_attack_and_is_flared() {
    // Only the regiment far off is worth going for.
    let mut ego = mood();
    likes(&mut ego, "house", -1000.0);
    let attack = |_: &World| Command::MoveOnto {
        organization: 0,
        piece: crate::Piece::Organization(1),
    };
    let w = way_past(None);
    let orders = planner(vec![ego.clone()]).thought(&w, 1);
    assert!(orders.contains(&attack(&w)), "{orders:?}");
    // A house in the middle region blocks the way.
    let w = way_past(Some([0.5, 0.5]));
    let mut p = planner(vec![ego.clone()]);
    let orders = p.thought(&w, 1);
    assert!(!orders.contains(&attack(&w)), "{orders:?}");
    let centre = w.regions.regions[1].centre;
    assert_eq!(
        (p.flares.own().iter())
            .map(|f| (f.asks, f.on, f.at, f.additive))
            .collect::<Vec<_>>(),
        [(super::flares::Asks::Attack, None, centre, false)]
    );
    // One in the attacked region doesn't.
    let w = way_past(Some([0.85, 0.8]));
    let orders = planner(vec![ego]).thought(&w, 1);
    assert!(orders.contains(&attack(&w)), "{orders:?}");
}

#[test]
fn it_knows_only_enemy_buildings_its_side_has_seen() {
    let w = testing::skirmish();
    let far = w.pathing.size() - 5.0;
    let mut w = testing::with_buildings(w, &[testing::building(50, 2, [far, far])]);
    let sight = data::Sight {
        range: 15.0,
        remote: 0.0,
    };
    w.rules.sights.insert(Id::from("squad"), sight);
    w.set_fog(data::FogSetting::Explored);
    w.tick();
    assert!(!w.sees_building(1, 0));
    let known = |w: &World, memory: &mut Vec<_>| {
        let picture = super::picture::Picture::new(w, 1, memory);
        picture
            .known
            .iter()
            .any(|k| k.piece == crate::Piece::Building(0))
    };
    let mut memory = Vec::new();
    assert!(!known(&w, &mut memory));
    // Once seen, it's remembered.
    w.units[0].position = [far - 5.0, far - 5.0];
    w.tick();
    assert!(w.sees_building(1, 0));
    assert!(known(&w, &mut memory));
    w.units[0].position = [5.0, 5.0];
    w.tick();
    assert!(!w.sees_building(1, 0));
    assert!(known(&w, &mut memory));
    // As its side's picture, such as a saved game gives back, has it.
    assert!(known(&w, &mut Vec::new()));
    w.buildings[0].pictured.clear();
    assert!(!known(&w, &mut Vec::new()));
}

// computer-players#follows-side-fog
#[test]
fn it_forgets_an_enemy_unit_once_its_side_loses_sight_of_it() {
    let mut w = testing::skirmish();
    let sight = data::Sight {
        range: 15.0,
        remote: 0.0,
    };
    w.rules.sights.insert(Id::from("squad"), sight);
    w.set_fog(data::FogSetting::Explored);
    let there = w.units[1].position;
    let mut memory = Vec::new();
    let mut knows = |w: &World| {
        let picture = super::picture::Picture::new(w, 1, &mut memory);
        (picture.known.iter()).any(|k| k.piece == Piece::Organization(1))
    };
    testing::shift(&mut w, 0, [there[0], there[1] - 5.0]);
    w.look();
    assert!(w.sees_units(1)[1]);
    assert!(knows(&w));
    let far = w.pathing.size() - 5.0;
    testing::shift(&mut w, 0, [far, far]);
    w.look();
    assert!(!w.sees_units(1)[1]);
    assert!(!knows(&w));
}

/// Player 1's rifleman and player 2's, both in the left half, as player
/// 1's computer player pictures the match.
fn pictured(change: impl Fn(&mut World)) -> (Vec<f32>, Vec<f32>, Vec<f32>, Vec<f32>) {
    let rifle = || testing::soldier(vec![testing::rifle(12.0, 10.0)]);
    let mut w = testing::battle(&[1, 2], vec![rifle(), rifle()], testing::at_war());
    rated_halves(&mut w);
    change(&mut w);
    let p = super::picture::Picture::new(&w, 1, &mut Vec::new());
    (p.friendly, p.enemy, p.friendly_static, p.enemy_static)
}

#[test]
fn things_switched_off_still_count_towards_their_sides_strength() {
    let (friendly, enemy, ..) = pictured(|_| {});
    assert!(friendly[0] > 0.0 && enemy[0] > 0.0);
    let off = pictured(|w| {
        let ids = [w.organizations[0].id, w.organizations[1].id];
        w.triggers.computer.off_for_things.extend(ids);
        w.triggers.computer.off_for_sides.insert(2);
    });
    assert_eq!((off.0, off.1), (friendly, enemy));
}

#[test]
fn a_regiment_with_a_member_that_cant_move_counts_as_static_strength() {
    let (friendly, _, friendly_static, _) = pictured(|w| w.units[0].speed_max = 0.0);
    assert_eq!(friendly[0], 0.0);
    assert!(friendly_static[0] > 0.0);
    let (_, enemy, _, enemy_static) = pictured(|w| w.units[1].speed_max = 0.0);
    assert_eq!(enemy[0], 0.0);
    assert!(enemy_static[0] > 0.0);
}

#[test]
fn a_border_is_felt_by_its_own_side_as_by_its_enemies() {
    let mut w = testing::with_buildings(
        testing::open_ground(),
        &[testing::building(90, 1, [10.0, 40.0])],
    );
    halves(&mut w);
    rate(&mut w, "house", 50.0);
    let borders = |w: &World| {
        let p = super::picture::Picture::new(w, 1, &mut Vec::new());
        (p.friendly_border, p.enemy_border, p.friendly_static)
    };
    let (friendly, enemy, held) = borders(&w);
    // It reaches the other half, which the house itself doesn't.
    assert!(friendly[1] > 0.0 && held[1] == 0.0);
    assert_eq!(enemy, [0.0, 0.0]);
    w.buildings[0].owner = 2;
    assert_eq!((borders(&w).0, borders(&w).1), (enemy, friendly));
}

/// Player 1's static strength in each half, with a house of its own in
/// each place `houses` names, changed by `change`.
fn statically_pictured(houses: &[[f32; 2]], change: impl Fn(&mut World)) -> Vec<f32> {
    let houses: Vec<_> = (houses.iter().enumerate())
        .map(|(i, &at)| testing::building(90 + i as u32, 1, at))
        .collect();
    let mut w = testing::with_buildings(testing::open_ground(), &houses);
    halves(&mut w);
    rate(&mut w, "house", 50.0);
    change(&mut w);
    super::picture::Picture::new(&w, 1, &mut Vec::new()).friendly_static
}

#[test]
fn a_building_spreads_its_strength_as_far_as_its_defence_controls() {
    let left = [[10.0, 40.0]];
    let alone = statically_pictured(&left, |_| {});
    assert!(alone[0] > 0.0);
    assert_eq!(alone[1], 0.0);
    // Its defence's control range reaches the other half, however short
    // its guard zone.
    let defended = statically_pictured(&left, |w| {
        w.buildings[0].fighter.notice = Some(1000.0);
        w.rules.guard_zones.insert(Id::from("house"), 1.0);
    });
    assert!(defended[1] > 0.0);
    // With no defence, its guard zone reaches as far.
    let guarded = statically_pictured(&left, |w| {
        w.rules.guard_zones.insert(Id::from("house"), 1000.0);
    });
    assert_eq!(guarded, defended);
    // One a regiment unpacked into spreads by its regiment's, one a lone
    // truck unpacked into by its own.
    let unpacked = |lone: bool| {
        statically_pictured(&left, |w| {
            w.buildings[0].fighter.notice = Some(1000.0);
            let truck = w.add_organization(&testing::truck());
            w.organizations[truck].unpacked_into = Some(0);
            w.buildings[0].unpacked_from = Some(truck);
            w.organizations[truck].control_range = 0.0;
            if !lone {
                w.organizations[truck].template = Id::from("regiment");
            }
            assert_eq!(w.lone(truck), lone);
        })
    };
    assert_eq!(unpacked(false)[1], 0.0);
    assert_eq!(unpacked(true), defended);
}

#[test]
fn a_regiment_whose_building_is_packing_up_stands_as_a_building_does() {
    let mut w = testing::with_buildings(
        testing::open_ground(),
        &[testing::building(9, 1, [10.0, 40.0])],
    );
    let truck = w.add_organization(&testing::truck());
    w.organizations[truck].unpacked_into = Some(0);
    assert!(!super::picture::fixed(&w, truck));
    w.buildings[0].packing = Some((0.0, 5.0));
    assert!(super::picture::fixed(&w, truck));
}

#[test]
fn a_citys_buildings_spread_their_strength_from_its_centre() {
    let (left, right) = ([10.0, 40.0], [70.0, 40.0]);
    let apart = statically_pictured(&[left, right], |_| {});
    assert!(apart[0] > 0.0 && apart[1] > 0.0);
    let city = statically_pictured(&[left, right], |w| {
        w.buildings[0].zone = Some(10.0);
        w.buildings[0].members = vec![w.buildings[1].id];
    });
    assert!((city[0] - apart[0] - apart[1]).abs() < 1e-3, "{city:?}");
    assert_eq!(city[1], 0.0);
}

#[test]
fn an_enemy_regiment_that_cant_move_blocks_the_way_as_a_building_does() {
    let blocks = |fixed: bool| {
        let rifle = || testing::soldier(vec![testing::rifle(12.0, 10.0)]);
        let mut w = testing::battle(&[1, 2], vec![rifle(), rifle()], testing::at_war());
        rated_halves(&mut w);
        if fixed {
            w.units[1].speed_max = 0.0;
        }
        let picture = super::picture::Picture::new(&w, 1, &mut Vec::new());
        super::route::blocking(&picture)[0]
    };
    assert!(!blocks(false));
    assert!(blocks(true));
}

#[test]
fn strength_is_weighed_by_its_value_as_it_stands() {
    let (whole, ..) = pictured(|_| {});
    let (hurt, ..) = pictured(|w| w.units[0].health /= 2.0);
    assert!(
        (hurt[0] - whole[0] / 2.0).abs() < whole[0] * 1e-4,
        "{hurt:?} {whole:?}"
    );
}

#[test]
fn a_target_is_worth_what_its_own_side_makes_of_it() {
    // Player 2 earns twice what player 1 does, past what it has plenty of.
    let houses = [
        testing::building(50, 2, [30.0, 30.0]),
        testing::building(51, 2, [30.0, 10.0]),
    ];
    let w = testing::with_buildings(testing::economy(), &houses);
    let house = w.buildings.len() - 1;
    let mut ego = mood();
    let management = &mut ego.goal_engine.resource_management;
    (
        management.stockpilable_plenty_value,
        management.stockpilable_plenty_need,
    ) = (30.0, 1.0);
    let picture = super::picture::Picture::new(&w, 1, &mut Vec::new());
    let piece = crate::Piece::Building(house);
    let parts = super::liking::Parts::TARGET;
    let worth = |side: u32| {
        let things = super::liking::things(&picture, piece);
        super::liking::worth(&ego, &picture, side, parts, &things)
    };
    assert_ne!(worth(1), worth(2));
    let liked = super::liking::priority(&ego, &picture, w.template_of(piece.into()), true);
    let reckoned = super::fighting::piece_worth(&ego, &picture, piece, parts);
    assert_eq!(reckoned, worth(2) + liked);
}

#[test]
fn enemy_strength_where_a_thing_stands_scales_what_it_brings() {
    let v = mood().goal_engine.actor_value;
    let factor = |own, enemy| super::liking::strength_factor(&v, own, enemy);
    assert!((factor(100.0, 60.0) - 0.49).abs() < 1e-6);
    // Held to the minimum before the exponent.
    assert_eq!(factor(100.0, 300.0), 0.25);
    // With no strength of its own, the minimum itself.
    assert_eq!(factor(0.0, 10.0), 0.5);
    assert_eq!(factor(0.0, 0.0), 1.0);
}

#[test]
fn a_thing_that_brings_less_than_nothing_is_divided_by_enemy_strength() {
    let rifle = || testing::soldier(vec![testing::rifle(12.0, 10.0)]);
    let mut w = testing::battle(&[1, 2], vec![rifle(), rifle()], testing::at_war());
    rated_halves(&mut w);
    // Its soldiers cost upkeep and bring nothing.
    let upkeep = data::Economy {
        upkeep: testing::amounts(&[("money", 10.0)]),
        ..Default::default()
    };
    let soldier = w.units[w.organizations[0].units[0]].template.clone();
    w.rules.economies.insert(soldier, upkeep);
    w.rules.economy = testing::economy().rules.economy;
    let ego = mood();
    let picture = super::picture::Picture::new(&w, 1, &mut Vec::new());
    let piece = crate::Piece::Organization(0);
    let things = super::liking::things(&picture, piece);
    let worth = |parts| super::liking::worth(&ego, &picture, 1, parts, &things);
    let brings = worth(super::liking::Parts::ECONOMIC);
    let region = picture.region(w.centre(0)).unwrap();
    let own = picture.owned[region];
    let enemy = picture.enemy[region] + picture.enemy_static[region];
    let factor = super::liking::strength_factor(&ego.goal_engine.actor_value, own, enemy);
    assert!(brings < 0.0 && factor < 1.0, "{brings} {factor}");
    let parts = super::liking::Parts {
        enemy: true,
        ..super::liking::Parts::ECONOMIC
    };
    assert!((worth(parts) - brings / factor).abs() < 1e-3);
}

#[test]
fn a_source_of_supply_is_worth_what_it_supplies_of_its_own() {
    let ego = mood();
    let with_supplies = |w: &World| {
        let picture = super::picture::Picture::new(w, 1, &mut Vec::new());
        let things = super::liking::things(&picture, crate::Piece::Building(0));
        let worth = |parts| super::liking::worth(&ego, &picture, 1, parts, &things);
        let parts = super::liking::Parts {
            supplies: true,
            ..super::liking::Parts::ECONOMIC
        };
        let depot = super::liking::things(&picture, crate::Piece::Building(1));
        let economic = super::liking::Parts::ECONOMIC;
        let depot = super::liking::worth(&ego, &picture, 1, economic, &depot);
        (worth(parts) - worth(economic), depot)
    };
    let scaling = ego.goal_engine.actor_value.scaling_mult;
    let (added, depot) = with_supplies(&depot_at([30.0, 20.0]));
    assert!(depot > 0.0);
    assert!((added - depot * scaling).abs() < 1e-3, "{added} {depot}");
    // Nothing out of its reach.
    let (added, _) = with_supplies(&depot_at([60.0, 60.0]));
    assert_eq!(added, 0.0);
}

#[test]
fn an_enemys_source_of_supply_is_worth_nothing_for_what_it_supplies() {
    let mut w = depot_at([30.0, 20.0]);
    w.buildings[0].owner = 2;
    let ego = mood();
    let picture = super::picture::Picture::new(&w, 1, &mut Vec::new());
    let things = super::liking::things(&picture, crate::Piece::Building(0));
    let worth = |parts| super::liking::worth(&ego, &picture, 2, parts, &things);
    let parts = super::liking::Parts::TARGET;
    let none = super::liking::Parts {
        supplies: false,
        ..parts
    };
    assert_eq!(worth(parts), worth(none));
}

#[test]
fn a_unit_is_worth_its_templates_strength_however_hurt() {
    let rifle = || testing::soldier(vec![testing::rifle(12.0, 10.0)]);
    let mut w = testing::battle(&[1, 2], vec![rifle(), rifle()], testing::at_war());
    rated_halves(&mut w);
    let ego = mood();
    let worth = |w: &World| {
        let picture = super::picture::Picture::new(w, 1, &mut Vec::new());
        let things = super::liking::things(&picture, crate::Piece::Organization(0));
        let parts = super::liking::Parts::MILITARY;
        super::liking::worth(&ego, &picture, 1, parts, &things)
    };
    let whole = worth(&w);
    w.units[0].health /= 2.0;
    assert_eq!(worth(&w), whole);
    // One that can't move goes by what it defends, here nothing.
    w.units[0].speed_max = 0.0;
    assert_eq!(worth(&w), 0.0);
}

#[test]
fn a_defence_counts_for_more_the_stronger_the_enemy_up_to_a_limit() {
    let v = mood().goal_engine.actor_value;
    let factor = |own, enemy, standing| super::liking::threat_factor(&v, own, enemy, standing);
    for standing in [true, false] {
        assert_eq!(factor(100.0, 49.0, standing), 0.0);
        assert_eq!(factor(100.0, 50.0, standing), 0.25);
        assert_eq!(factor(100.0, 200.0, standing), 4.0);
    }
    // Past it, one standing is held there and a new one isn't worth it.
    for own in [100.0, 0.0] {
        assert_eq!(factor(own, 300.0, true), 4.0);
        assert_eq!(factor(own, 300.0, false), 0.0);
    }
    // Nor is there any telling with neither side there.
    for standing in [true, false] {
        assert!(factor(0.0, 0.0, standing).is_nan());
    }
}

/// Player 1's armed house, reaching 20, with its depot at `depot`, and
/// what the house is worth to it as a defence where `own` strength of its
/// side's meets `enemy`, `left` enemy things having gone.
fn defended_depot(depot: [f32; 2], own: f32, enemy: f32, left: usize) -> (f32, f32) {
    defended(depot_at(depot), own, enemy, left)
}

/// The same of `w`, from [`depot_at`].
fn defended(mut w: World, own: f32, enemy: f32, left: usize) -> (f32, f32) {
    rate(&mut w, "house", 50.0);
    w.buildings[0].fighter.notice = Some(20.0);
    let ego = mood();
    let mut picture = super::picture::Picture::new(&w, 1, &mut Vec::new());
    let region = picture.region(w.buildings[0].position).unwrap();
    (picture.owned[region], picture.enemy[region]) = (own, enemy);
    picture.departed[region] = left;
    assert!(!w.regions.bottleneck(region));
    let worth = |b, parts| {
        let things = super::liking::things(&picture, crate::Piece::Building(b));
        super::liking::worth(&ego, &picture, 1, parts, &things)
    };
    let economic = super::liking::Parts::ECONOMIC;
    let military = super::liking::Parts::MILITARY;
    let scaling = ego.goal_engine.actor_value.scaling_mult;
    let defends = (worth(0, military) - worth(0, economic)) / scaling;
    (defends, worth(1, economic))
}

#[test]
fn a_defence_is_worth_what_it_covers_of_its_own() {
    // Within 0.6 of its reach.
    let (worth, depot) = defended_depot([30.0, 20.0], 100.0, 100.0, 0);
    assert!(depot > 0.0);
    assert!((worth - depot).abs() < 1e-3, "{worth} {depot}");
    // More where the enemy is stronger.
    let (worth, depot) = defended_depot([30.0, 20.0], 100.0, 200.0, 0);
    assert!((worth - 4.0 * depot).abs() < 1e-3, "{worth} {depot}");
    // Nothing where the enemy is weak, or for what stands further off.
    assert!(defended_depot([30.0, 20.0], 100.0, 10.0, 0).0.abs() < 1e-3);
    assert!(defended_depot([60.0, 60.0], 100.0, 100.0, 0).0.abs() < 1e-3);
}

// computer-players#static-military-worth
#[test]
fn a_defence_gains_by_each_free_marker_in_its_region_but_its_own() {
    // The depot's out of its reach.
    let mut w = depot_at([60.0, 60.0]);
    let house = w.buildings[0].position;
    let far = w.pathing.size() - 1.0;
    let region = |at| w.regions.at(at);
    let elsewhere = region([far, far]) != region(house);
    mark(&mut w, 900, [house[0], house[1] + 40.0]);
    mark(&mut w, 901, house);
    mark(&mut w, 902, [far, far]);
    let markers = if elsewhere { 1.0 } else { 2.0 };
    let gains = |w: &World, enemy| defended(w.clone(), 100.0, enemy, 0).0;
    assert!((gains(&w, 100.0) - 200.0 * markers).abs() < 1e-2);
    assert!((gains(&w, 200.0) - 800.0 * markers).abs() < 1e-2);
    assert!(gains(&w, 10.0).abs() < 1e-2);
    w.props[0].marker.as_mut().unwrap().under = Some(99);
    assert!((gains(&w, 100.0) - 200.0 * (markers - 1.0)).abs() < 1e-2);
}

#[test]
fn a_defence_gains_by_enemies_leaving_its_region_however_weak_they_are() {
    let (worth, _) = defended_depot([60.0, 60.0], 100.0, 10.0, 3);
    assert!((worth - 60.0).abs() < 1e-3, "{worth}");
    // Even with neither side there, while it covers nothing.
    let (worth, _) = defended_depot([60.0, 60.0], 0.0, 0.0, 3);
    assert!((worth - 60.0).abs() < 1e-3, "{worth}");
}

#[test]
fn a_defence_covering_something_has_no_worth_where_neither_side_has_strength() {
    let (worth, _) = defended_depot([30.0, 20.0], 0.0, 0.0, 3);
    assert!(worth.is_nan(), "{worth}");
}

#[test]
fn a_new_defence_isnt_built_where_its_worth_has_no_value() {
    let mut w = builder();
    let site = w.rules.buildable.get_mut(&Id::from("bunker")).unwrap();
    site.fighter.notice = Some(1000.0);
    let orders = planner(vec![likes_bunkers()]).thought(&w, 1);
    assert!(builds(&orders), "{orders:?}");
    // Armed, it would cover the house, with no strength of either side's
    // about.
    rate(&mut w, "bunker", 50.0);
    let orders = planner(vec![likes_bunkers()]).thought(&w, 1);
    assert!(!builds(&orders), "{orders:?}");
}

/// A repair of player 1's house in [`damaged_house`] worth `priority`.
fn repair_worth(w: &World, priority: f32) -> super::planner::Goal {
    let b = w.buildings.len() - 1;
    super::planner::Goal {
        key: Key::Repair(b),
        priority,
        cost: 0.0,
        work: Work::Repair {
            piece: crate::Piece::Building(b),
            at: w.buildings[b].position,
        },
    }
}

#[test]
fn a_goal_with_no_value_goes_on_only_if_it_was_carried_out_or_is_new() {
    let mut w = damaged_house(0.5);
    let goal = repair_worth(&w, super::liking::NO_VALUE);
    let goes_on = |w: &World, p: &mut Planner| {
        let mut goals = vec![goal.clone()];
        p.weigh(w, &mut goals);
        !goals.is_empty()
    };
    let mut p = planner(vec![mood()]);
    assert!(goes_on(&w, &mut p));
    p.meet(&super::picture::Picture::new(&w, 1, &mut Vec::new()));
    assert!(!goes_on(&w, &mut p));
    p.carry(goal.key.clone());
    assert!(goes_on(&w, &mut p));
    // Another side's now, it's new again.
    let mut p = planner(vec![mood()]);
    p.meet(&super::picture::Picture::new(&w, 1, &mut Vec::new()));
    let house = w.buildings.len() - 1;
    w.buildings[house].owner = 2;
    assert!(goes_on(&w, &mut p));
}

#[test]
fn an_attack_with_no_value_leaves_those_near_it_to_gain_units() {
    let mut w = testing::skirmish();
    rated_halves(&mut w);
    let attack = |key, priority| super::planner::Goal {
        key,
        priority,
        cost: 0.0,
        work: Work::Force {
            region: 1,
            to: w.centre(1),
            attack: true,
            walled: false,
            approach: super::planner::Approach::Move,
            strength: super::fighting::wanted(
                &mood(),
                &super::picture::Picture::new(&w, 1, &mut Vec::new()),
                1,
                true,
                false,
                0.0,
            ),
        },
    };
    let goals = vec![
        attack(Key::Attack(1), 1000.0),
        attack(
            Key::AttackThing(crate::Piece::Organization(1)),
            super::liking::NO_VALUE,
        ),
    ];
    let mut memory = Vec::new();
    let picture = super::picture::Picture::new(&w, 1, &mut memory);
    let chosen = super::choosing::choose(&planner(vec![mood()]), &picture, goals);
    let on = chosen.serving.get(&Member::Organization(0));
    assert_eq!(on, Some(&Key::Attack(1)));
}

#[test]
fn an_air_attack_with_no_value_strikes_nothing() {
    let mut w = airfield(100.0);
    halves(&mut w);
    let struck = |priority| {
        let target = crate::Piece::Building(2);
        let goal = super::planner::Goal {
            key: Key::AirAttack(target),
            priority,
            cost: 0.0,
            work: Work::AirAttack {
                target,
                at: w.buildings[2].position,
                seen: true,
            },
        };
        let picture = super::picture::Picture::new(&w, 1, &mut Vec::new());
        let chosen = super::choosing::choose(&planner(vec![mood()]), &picture, vec![goal]);
        chosen.struck.len()
    };
    assert_eq!(struck(1000.0), 1);
    assert_eq!(struck(super::liking::NO_VALUE), 0);
}

#[test]
fn a_way_blocked_by_what_it_would_leave_alone_is_hardly_flared() {
    let mut w = testing::skirmish();
    rated_halves(&mut w);
    let mut ego = mood();
    likes(&mut ego, "squad", -1000.0);
    let p = planner(vec![ego]);
    let mut memory = Vec::new();
    let picture = super::picture::Picture::new(&w, 1, &mut memory);
    let region = picture.region(w.centre(1)).unwrap();
    let priority = p.way_blocked(&picture, region).priority;
    assert!(priority > 0.0 && priority < 0.001, "{priority}");
}

#[test]
fn a_way_blocked_by_what_no_attack_is_aimed_at_is_flared_by_its_worth() {
    let house = testing::building(50, 2, [10.0, 30.0]);
    let mut w = testing::with_buildings(testing::skirmish(), &[house]);
    w.units[1].died = Some(0.0);
    rated_halves(&mut w);
    let p = planner(vec![likes_houses()]);
    let flared = |w: &World| {
        let picture = super::picture::Picture::new(w, 1, &mut Vec::new());
        let region = picture.region(w.buildings[0].position).unwrap();
        p.way_blocked(&picture, region).priority
    };
    let target = flared(&w);
    w.buildings[0].fighter.destructible = false;
    assert_eq!(flared(&w), target);
}

#[test]
fn a_goal_with_no_value_keeps_its_units_and_gains_none() {
    let w = damaged_house(0.5);
    let goal = repair_worth(&w, super::liking::NO_VALUE);
    let other = |priority| super::planner::Goal {
        key: Key::Construct(0),
        priority,
        cost: 0.0,
        work: Work::Sent {
            workers: vec![0],
            region: 0,
            order: Command::Stop { organization: 0 },
            busy: Vec::new(),
            bonus: 0.0,
            strength: None,
        },
    };
    // Which goal has the engineer after a think that `on` starts with him.
    let serving = |on: Option<Key>, goals: Vec<super::planner::Goal>| {
        let mut p = planner(vec![mood()]);
        if let Some(key) = on {
            p.serve(Member::Organization(0), key);
        }
        let mut memory = Vec::new();
        let picture = super::picture::Picture::new(&w, 1, &mut memory);
        let chosen = super::choosing::choose(&p, &picture, goals);
        assert!(chosen.carried.contains(&goal.key));
        chosen.serving.get(&Member::Organization(0)).cloned()
    };
    let repairing = Some(goal.key.clone());
    assert_eq!(serving(None, vec![goal.clone()]), None);
    assert_eq!(serving(repairing.clone(), vec![goal.clone()]), repairing);
    // One with a value takes him, and he doesn't come back.
    let both = vec![other(1.0), goal.clone()];
    let building = Some(Key::Construct(0));
    assert_eq!(serving(repairing, both.clone()), building);
    assert_eq!(serving(building.clone(), both), building);
}

#[test]
fn a_source_of_supply_counts_what_stands_at_the_edge_of_its_range() {
    let mut w = depot_at([60.0, 60.0]);
    let spot = w.buildings[0].position;
    let edge = [spot[0] + 30.0, spot[1]];
    w.buildings[1].position = edge;
    let supplies = |w: &World| {
        let ego = mood();
        let picture = super::picture::Picture::new(w, 1, &mut Vec::new());
        let things = super::liking::things(&picture, crate::Piece::Building(0));
        let parts = super::liking::Parts {
            supplies: true,
            ..super::liking::Parts::ECONOMIC
        };
        let economic = super::liking::Parts::ECONOMIC;
        let worth = |parts| super::liking::worth(&ego, &picture, 1, parts, &things);
        worth(parts) - worth(economic)
    };
    // At the edge of its range is within it.
    assert!(supplies(&w) > 0.0);
    w.buildings[1].position[0] += 0.5;
    assert_eq!(supplies(&w), 0.0);
}

#[test]
fn a_defence_covers_a_regiment_whole_by_its_own_position() {
    let rifle = || testing::soldier(vec![testing::rifle(12.0, 10.0)]);
    let mut w = testing::battle(&[1, 2], vec![rifle(), rifle()], testing::at_war());
    w.add_buildings(&[testing::building(9, 1, [30.0, 30.0])]);
    rated_halves(&mut w);
    rate(&mut w, "house", 50.0);
    let house = w.buildings.len() - 1;
    w.buildings[house].fighter.notice = Some(20.0);
    // Its soldiers bring money.
    let makes = data::Economy {
        production: testing::amounts(&[("money", 10.0)]),
        ..Default::default()
    };
    let soldier = w.units[w.organizations[0].units[0]].template.clone();
    w.rules.economies.insert(soldier, makes);
    w.rules.economy = testing::economy().rules.economy;
    let covers = |regiment: [f32; 2], members: [f32; 2]| {
        let mut w = w.clone();
        testing::put_organization(&mut w, 0, regiment);
        for u in w.organizations[0].units.clone() {
            w.units[u].position = members;
        }
        assert!(!w.lone(0));
        let ego = mood();
        let mut picture = super::picture::Picture::new(&w, 1, &mut Vec::new());
        let region = picture.region(w.buildings[house].position).unwrap();
        (picture.owned[region], picture.enemy[region]) = (100.0, 100.0);
        let things = super::liking::things(&picture, crate::Piece::Building(house));
        let worth = |parts| super::liking::worth(&ego, &picture, 1, parts, &things);
        worth(super::liking::Parts::MILITARY) - worth(super::liking::Parts::ECONOMIC)
    };
    assert!(covers([30.0, 25.0], [10.0, 10.0]) > 0.0);
    assert_eq!(covers([10.0, 10.0], [30.0, 25.0]), 0.0);
}

#[test]
fn a_building_is_weighed_for_building_by_enemy_strength_at_its_spot() {
    let rifle = || testing::soldier(vec![testing::rifle(12.0, 10.0)]);
    let mut w = testing::battle(&[1, 2], vec![rifle(), rifle()], testing::at_war());
    rated_halves(&mut w);
    let economy = testing::economy();
    w.rules.economy = economy.rules.economy.clone();
    w.rules.economies = economy.rules.economies.clone();
    let ego = mood();
    let picture = super::picture::Picture::new(&w, 1, &mut Vec::new());
    let house = Id::from("house");
    let at = w.centre(1);
    let region = picture.region(at).unwrap();
    assert!(picture.enemy[region] > 0.0);
    let worth = |at| {
        let one = super::liking::to_build(&w, &house, at);
        super::liking::worth(&ego, &picture, 1, super::liking::Parts::ALL, &[one])
    };
    let anywhere = worth(None);
    assert!(anywhere > 0.0);
    assert!(worth(Some(at)) < anywhere);
}

/// [`mood`] boosting repairs as AA's does, liking houses by 100.
fn repairs_houses() -> Ego {
    let mut ego = mood();
    likes(&mut ego, "house", 100.0);
    ego.goal_engine.goal_priority.push(GoalPriority {
        goal_ids: Some(Id::from("REPAIR")),
        multiplier: 10.0,
        bonus: 10000.0,
        ..Default::default()
    });
    ego
}

/// [`builder`], its house one its engineer can repair, at `health` of
/// its full health.
fn damaged_house(health: f32) -> World {
    let mut w = builder();
    let house = w.buildings.len() - 1;
    w.buildings[house]
        .fighter
        .flags
        .push(Id::from("constructable"));
    w.buildings[house].health = health * w.building_max_health(house);
    w
}

fn repairs(orders: &[Command]) -> Vec<&Command> {
    (orders.iter())
        .filter(|o| matches!(o, Command::Repair { .. }))
        .collect()
}

#[test]
fn it_sends_its_engineer_to_repair_a_damaged_building() {
    let w = damaged_house(0.5);
    let house = w.buildings.len() - 1;
    let orders = planner(vec![repairs_houses()]).thought(&w, 1);
    let piece = crate::Piece::Building(house);
    assert_eq!(
        repairs(&orders),
        [&Command::Repair {
            organization: 0,
            piece
        }]
    );
    // Already at it, it isn't told again.
    let mut w = w;
    w.apply(1, repairs(&orders)[0].clone()).unwrap();
    let mut p = planner(vec![repairs_houses()]);
    p.serve(Member::Organization(0), super::planner::Key::Repair(house));
    assert_eq!(repairs(&p.thought(&w, 1)), Vec::<&Command>::new());
}

#[test]
fn its_engineer_builds_again_once_what_it_was_repairing_is_taken() {
    let mut w = damaged_house(0.5);
    let house = w.buildings.len() - 1;
    let piece = crate::Piece::Building(house);
    let repair = Command::Repair {
        organization: 0,
        piece,
    };
    w.apply(1, repair).unwrap();
    // It still has another there to build beside.
    w.add_buildings(&[testing::building(10, 1, [25.0, 25.0])]);
    // It likes repairing the house more than building.
    let mut ego = repairs_houses();
    likes(&mut ego, "bunker", 100.0);
    let orders = |w: &World| {
        let mut p = planner(vec![ego.clone()]);
        p.serve(Member::Organization(0), Key::Repair(house));
        p.thought(w, 1)
    };
    assert!(!builds(&orders(&w)), "it's busy");
    w.buildings[house].owner = 2;
    assert_eq!(w.organizations[0].task.mending, Some(piece));
    assert!(builds(&orders(&w)));
}

#[test]
fn it_repairs_nothing_at_full_health() {
    let orders = planner(vec![repairs_houses()]).thought(&damaged_house(1.0), 1);
    assert_eq!(repairs(&orders), Vec::<&Command>::new());
}

/// [`testing::economy`]'s HQ supplying 30 round it, and a depot of
/// player 1's that needs supply, packs and stands at `at`.
fn depot_at(at: [f32; 2]) -> World {
    let mut w = testing::economy();
    (w.rules.supplies).insert(Id::from("house"), testing::supply(30.0, false, 0.0));
    let mut depot = testing::building(7, 1, at);
    depot.template = "depot".into();
    w.add_buildings(&[depot]);
    w.rules.packing.insert(Id::from("depot"), testing::packs());
    let economy = w.rules.economies.get_mut(&Id::from("depot")).unwrap();
    economy.supply_required = true;
    halves(&mut w);
    testing::run(&mut w, 1.0);
    w
}

fn packs(orders: &[Command]) -> Vec<&Command> {
    (orders.iter())
        .filter(|o| matches!(o, Command::Pack { .. }))
        .collect()
}

#[test]
fn it_packs_a_building_out_of_supply_to_take_it_back_in() {
    let w = depot_at([60.0, 60.0]);
    let orders = planner(vec![mood()]).thought(&w, 1);
    assert_eq!(packs(&orders), [&Command::Pack { building: 1 }]);
    // Not one in supply.
    let orders = planner(vec![mood()]).thought(&depot_at([30.0, 20.0]), 1);
    assert_eq!(packs(&orders), Vec::<&Command>::new());
}

#[test]
fn it_packs_nothing_while_its_side_has_no_source_of_supply() {
    let mut w = depot_at([60.0, 60.0]);
    // The HQ only relays, so gives no supply of its own.
    (w.rules.supplies).insert(Id::from("house"), testing::supply(30.0, true, 0.0));
    let orders = planner(vec![mood()]).thought(&w, 1);
    assert_eq!(packs(&orders), Vec::<&Command>::new());
}

/// [`mood`] weighing a thing's sale alone, with no random amount.
fn sells_by_sale_value() -> Ego {
    let mut ego = mood();
    let d = &mut ego.goal_engine.destroy;
    d.fuzzy_factor = 0.0;
    d.economic_value_mult = 0.0;
    ego
}

/// [`base`], its HQ costing 100 and one that can be sold, with player 1
/// holding `money`.
fn sellable_hq(money: f32) -> World {
    let mut w = base();
    w.rules.sellable.insert(Id::from("house"));
    let house = w.rules.economies.get_mut(&Id::from("house")).unwrap();
    house.cost = testing::amounts(&[("money", 100.0)]);
    w.set_stockpile(1, money);
    w
}

fn sells(orders: &[Command]) -> bool {
    (orders.iter()).any(|o| matches!(o, Command::Sell { .. }))
}

#[test]
fn it_sells_a_building_for_its_price_only_once_its_money_runs_out() {
    let orders = planner(vec![sells_by_sale_value()]).thought(&sellable_hq(500.0), 1);
    assert!(!sells(&orders), "{orders:?}");
    let orders = planner(vec![sells_by_sale_value()]).thought(&sellable_hq(0.0), 1);
    assert!(sells(&orders), "{orders:?}");
}

#[test]
fn it_sells_nothing_whose_loss_would_leave_it_short() {
    let mut w = sellable_hq(0.0);
    // Two companies keep up more ammo than is made without the HQ.
    testing::company(&mut w, 1);
    testing::company(&mut w, 1);
    let orders = planner(vec![sells_by_sale_value()]).thought(&w, 1);
    assert!(!sells(&orders), "{orders:?}");
}

/// [`mood`] rid of anything worth nothing that the enemy is stronger
/// round, for the first 300 seconds it holds it.
fn denies() -> Ego {
    let mut ego = mood();
    let d = &mut ego.goal_engine.destroy;
    (d.base_priority, d.fuzzy_factor) = (-100.0, 0.0);
    // Its trucks would rather unpack.
    ego.goal_engine.unpacking.base_priority = -10000.0;
    ego
}

fn disbands(orders: &[Command]) -> bool {
    (orders.iter()).any(|o| matches!(o, Command::Disband { .. }))
}

#[test]
fn it_disbands_a_new_thing_worth_nothing_where_the_enemy_is_stronger() {
    let mut w = rated_halves_with_truck_and_enemy();
    let mut p = planner(vec![denies()]);
    let orders = p.thought(&w, 1);
    assert!(disbands(&orders), "{orders:?}");
    // Held longer than it looks back, it keeps it.
    let mut p = planner(vec![denies()]);
    p.thought(&w, 1);
    w.time += 301.0;
    let orders = p.thought(&w, 1);
    assert!(!disbands(&orders), "{orders:?}");
}

// computer-players#destroy-goal
#[test]
fn it_disbands_an_unpacked_hq_it_cant_sell_under_siege() {
    let mut w = rated_halves_with_truck_and_enemy();
    let r = testing::stored_hq(&mut w);
    w.rules.sellable.insert(w.buildings[0].template.clone());
    w.rules.economy.sell_under_siege = false;
    let orders = |w: &World| {
        let mut orders = planner(vec![denies()]).thought(w, 1);
        orders.retain(|o| {
            *o == Command::Sell { building: 0 } || *o == Command::Disband { organization: r }
        });
        orders
    };
    assert_eq!(orders(&w), [Command::Sell { building: 0 }]);
    w.buildings[0].besieged = Some(w.time + 100.0);
    let disband = Command::Disband { organization: r };
    assert_eq!(orders(&w), std::slice::from_ref(&disband));
    // Not one it's kept from ordering.
    let mut off = w.clone();
    let id = off.organizations[r].id;
    off.triggers.computer.off_for_things.insert(id);
    assert_eq!(orders(&off), []);
    w.apply(1, disband).unwrap();
    assert!(w.buildings[0].gone());
}

/// [`rated_halves`] with a truck of player 1's beside a rifleman of
/// player 2's.
fn rated_halves_with_truck_and_enemy() -> World {
    let mut w = testing::headquarters();
    let mut truck = testing::truck();
    truck.owner = 1;
    w.add_organization(&truck);
    let fighter = testing::soldier(vec![testing::rifle(12.0, 10.0)]);
    let mut enemy = testing::raised_company(&mut w, 2);
    for m in &mut enemy.members {
        m.fighter = Some(fighter.clone());
        m.template = "soldier".into();
    }
    w.add_organization(&enemy);
    rated_halves(&mut w);
    w
}

/// [`builder`] with a bunker site its engineer started where `p`, liking
/// bunkers, first had it build, and then left, with `p`'s period to plan
/// again out.
fn abandoned_site(p: &mut Planner) -> World {
    let mut w = builder();
    let orders = p.thought(&w, 1);
    let Some(build) = orders.iter().find(|o| matches!(o, Command::Build { .. })) else {
        panic!("{orders:?}");
    };
    w.apply(1, build.clone()).unwrap();
    testing::run_until(&mut w, 30.0, |w| w.buildings.iter().any(|b| b.constructing));
    w.apply(1, Command::Stop { organization: 0 }).unwrap();
    testing::run(&mut w, 31.0);
    w
}

/// [`mood`] liking bunkers.
fn likes_bunkers() -> Ego {
    let mut ego = mood();
    likes(&mut ego, "bunker", 100.0);
    ego
}

fn site_of(w: &World) -> crate::Piece {
    let b = (w.buildings.iter()).position(|b| b.constructing).unwrap();
    crate::Piece::Building(b)
}

#[test]
fn it_sends_its_engineer_back_to_a_site_left_unfinished() {
    let w = abandoned_site(&mut planner(vec![likes_bunkers()]));
    let mut ego = repairs_houses();
    likes(&mut ego, "bunker", 100.0);
    // Building, which would work on the site too, is left out.
    ego.goal_engine.goal_priority.push(GoalPriority {
        goal_ids: Some(Id::from("CONSTRUCT")),
        minimum: f32::MAX,
        ..Default::default()
    });
    let orders = planner(vec![ego]).thought(&w, 1);
    let repair = Command::Repair {
        organization: 0,
        piece: site_of(&w),
    };
    assert!(orders.contains(&repair), "{orders:?}");
}

#[test]
fn a_construct_goal_is_worth_more_once_it_holds_its_builder() {
    let w = builder();
    let worth = |most: f32, held: bool, bonus: f32, set: &[Member]| {
        let mut ego = mood();
        ego.goal_engine.construction.construct_max_multiplier = most;
        let mut p = planner(vec![ego]);
        let key = super::planner::Key::Construct(0);
        if held {
            p.serve(Member::Organization(0), key.clone());
        }
        let goal = super::planner::Goal {
            key,
            priority: 100.0,
            cost: 0.0,
            work: Work::Sent {
                busy: vec![0],
                bonus,
                workers: vec![0],
                region: 0,
                order: Command::Stop { organization: 0 },
                strength: None,
            },
        };
        let mut memory = Vec::new();
        let picture = super::picture::Picture::new(&w, 1, &mut memory);
        super::choosing::worth_with(&p, &picture, vec![goal], 0, set)
    };
    let engineer = [Member::Organization(0)];
    assert_eq!(worth(3.0, false, 0.0, &engineer), 100.0);
    assert_eq!(worth(3.0, true, 0.0, &engineer), 200.0);
    assert_eq!(worth(3.0, true, 0.0, &[]), 0.0);
    assert_eq!(worth(0.5, true, 0.0, &engineer), 75.0);
    assert_eq!(worth(1.0, true, 0.0, &engineer), 100.0);
    // The bonus for work under way isn't multiplied, and needs the builder.
    assert_eq!(worth(3.0, true, 2000.0, &engineer), 2200.0);
    assert_eq!(worth(3.0, true, 2000.0, &[]), 0.0);
}

// computer-players#goal-weighing
#[test]
fn a_construct_or_unpack_goal_is_worth_less_the_further_it_is_and_by_its_preferences() {
    let w = builder();
    let speed = w.unhurried_speed(0);
    let far = w.regions.travel(0)[1];
    assert_eq!(w.regions.at(w.centre(0)), Some(0));
    let worth = |key: Key, region: usize, multiplier: f32| {
        let mut ego = mood();
        // As far as the other half takes half the time it allows.
        ego.goal_engine.travel_time.max_travel_time = 2.0 * far / speed;
        ego.goal_engine.travel_time.travel_time_exponent = 2.0;
        ego.goal_engine.goal_priority.push(GoalPriority {
            goal_ids: Some(Id::from(key.kind())),
            actor_preference: vec![ActorPreference {
                actor_ids: Some(w.organizations[0].template.clone()),
                value: 10.0,
                multiplier,
                ..Default::default()
            }],
            ..Default::default()
        });
        let goal = super::planner::Goal {
            key,
            priority: 100.0,
            cost: 0.0,
            work: Work::Sent {
                workers: vec![0],
                region,
                order: Command::Stop { organization: 0 },
                busy: vec![0],
                bonus: 90.0,
                strength: None,
            },
        };
        let mut memory = Vec::new();
        let picture = super::picture::Picture::new(&w, 1, &mut memory);
        let set = [Member::Organization(0)];
        super::choosing::worth_with(&planner(vec![ego]), &picture, vec![goal], 0, &set)
    };
    for key in [Key::Construct(0), Key::Unpack(0)] {
        assert_eq!(worth(key.clone(), 0, 1.0), 200.0);
        assert_eq!(worth(key.clone(), 0, 2.0), 400.0);
        let away = worth(key, 1, 2.0);
        assert!((away - 400.0 * 0.36).abs() < 0.01, "{away}");
    }
}

// computer-players#travel-distance
#[test]
fn travel_to_a_goal_keeps_to_ground_of_the_kind_its_unit_is_on() {
    let mut w = shores();
    let mut company = testing::raised_company(&mut w, 1);
    company.place([12.0, 40.0], [0.0, 1.0]);
    let r = w.add_organization(&company);
    let mut memory = Vec::new();
    let picture = super::picture::Picture::new(&w, 1, &mut memory);
    let distance = |to, held| super::liking::distance_to(&picture, r, to, held);
    assert_eq!(
        [0, 1].map(|to| distance(to, false)),
        [Some(0.0), Some(20.0)]
    );
    // Neither into the water nor over it to the islet.
    assert_eq!([2, 3].map(|to| distance(to, false)), [None, None]);
    // Already on a goal there, it's as far as the shore nearest the islet,
    // and no way at all from the water.
    assert_eq!([2, 3].map(|to| distance(to, true)), [Some(0.0), Some(20.0)]);
}

// computer-players#attach-goal
#[test]
fn an_attach_goal_leaves_its_company_on_the_goal_it_serves() {
    let mut w = testing::division();
    halves(&mut w);
    rate(&mut w, "soldier", 50.0);
    let mut p = planner(vec![mood()]);
    let mut memory = Vec::new();
    let picture = super::picture::Picture::new(&w, 1, &mut memory);
    let mut goals = super::economy::goals(&mut p, &picture);
    goals.retain(|g| matches!(g.key, Key::Attach(1)));
    assert_eq!(goals.len(), 1);
    goals.push(fight(0, false, 1.0, &w));
    let chosen = super::choosing::choose(&p, &picture, goals);
    let attach = Command::AttachTo {
        organization: 1,
        hq: 50,
    };
    assert!(chosen.orders.contains(&attach), "{:?}", chosen.orders);
    let serving = chosen.serving.get(&Member::Organization(1));
    assert_eq!(serving, Some(&Key::Defend(0)));
}

// computer-players#thing-control-off
#[test]
fn a_detached_company_switched_off_isnt_attached() {
    let mut w = testing::division();
    let attaches = |w: &World| {
        let mut memory = Vec::new();
        let picture = super::picture::Picture::new(w, 1, &mut memory);
        let goals = super::economy::goals(&mut planner(vec![mood()]), &picture);
        goals.iter().any(|g| g.key == Key::Attach(1))
    };
    assert!(attaches(&w));
    let id = w.organizations[1].id;
    w.triggers.computer.off_for_things.insert(id);
    assert!(!attaches(&w));
}

// computer-players#attach-goal
#[test]
fn a_company_attaches_to_the_first_headquarters_with_room_however_far() {
    let mut w = testing::division();
    // Nearer than the first.
    testing::numbered_truck(&mut w, 70, 1, [26.0, 24.0]);
    let order = |w: &World| {
        let mut memory = Vec::new();
        let picture = super::picture::Picture::new(w, 1, &mut memory);
        let goals = super::economy::goals(&mut planner(vec![mood()]), &picture);
        let goal = goals.into_iter().find(|g| g.key == Key::Attach(1));
        match goal.expect("an attach goal").work {
            Work::Order(order) => order,
            _ => panic!("not an order"),
        }
    };
    let to = |hq| Command::AttachTo {
        organization: 1,
        hq,
    };
    assert_eq!(w.attaches_to(1), Some(70));
    assert_eq!(order(&w), to(50));
    w.apply(1, order(&w)).unwrap();
    assert_eq!(w.organizations[1].hq, Some(50));
    // The next, once the first is full.
    w.organizations[1].hq = None;
    for l in w.rules.logistics.values_mut() {
        l.attachments = l.attachments.map(|_| 1);
    }
    let r = w.add_organization(&testing::raised_company(&mut w.clone(), 1));
    w.organizations[r].hq = Some(50);
    assert_eq!(order(&w), to(70));
}

/// The construct goal `p` makes of `w`, and what it's worth with each of
/// `sets` on it.
fn construct_goal(p: &mut Planner, w: &World, sets: &[&[usize]]) -> (Goal, Vec<f32>) {
    let mut memory = Vec::new();
    let picture = super::picture::Picture::new(w, 1, &mut memory);
    let goals = super::economy::goals(p, &picture);
    let goal = (goals.into_iter())
        .find(|g| matches!(g.key, Key::Construct(_)))
        .expect("a construct goal");
    let worths = (sets.iter())
        .map(|set| {
            let set: Vec<Member> = set.iter().map(|&r| Member::Organization(r)).collect();
            super::choosing::worth_with(p, &picture, vec![goal.clone()], 0, &set)
        })
        .collect();
    (goal, worths)
}

/// [`likes_bunkers`] with no repair goals, which would work on a site too.
fn builds_only() -> Ego {
    let mut ego = likes_bunkers();
    ego.goal_engine.goal_priority.push(GoalPriority {
        goal_ids: Some(Id::from("REPAIR")),
        minimum: f32::MAX,
        ..Default::default()
    });
    ego
}

// computer-players#construct-in-progress
#[test]
fn its_construct_goal_keeps_the_builder_at_work_on_its_site_for_the_bonus() {
    let mut ego = builds_only();
    ego.goal_engine.construction.construct_in_progress_bonus = 2000.0;
    let mut p = planner(vec![ego]);
    let mut w = abandoned_site(&mut p);
    let repair = Command::Repair {
        organization: 0,
        piece: site_of(&w),
    };
    // Nobody's working on it: no bonus, and its engineer is sent.
    let (goal, idle) = construct_goal(&mut p, &w, &[&[0]]);
    assert_eq!(idle, [goal.priority]);
    assert!(p.thought(&w, 1).contains(&repair));
    // Once it is, the goal gains the bonus apart from its priority, and
    // keeps the engineer without ordering it again.
    w.apply(1, repair.clone()).unwrap();
    let (goal, busy) = construct_goal(&mut p, &w, &[&[0]]);
    assert_eq!(busy, [goal.priority + 2000.0]);
    testing::run(&mut w, 31.0);
    let orders = p.thought(&w, 1);
    assert!(!orders.contains(&repair) && !builds(&orders), "{orders:?}");
    let served = p.served(Member::Organization(0));
    assert!(matches!(served, Some(Key::Construct(_))), "{served:?}");
}

/// Has the company at `r` be a second engineer like player 1's first.
fn second_engineer(w: &mut World, r: usize) {
    let engineer = w.units[w.organizations[0].units[0]].fighter.clone();
    let u = w.organizations[r].units[0];
    w.units[u].fighter = engineer;
    w.organizations[r].owner = 1;
}

#[test]
fn its_construct_goal_sends_no_second_builder_while_it_holds_one_at_work() {
    let mut p = planner(vec![builds_only()]);
    let mut w = abandoned_site(&mut p);
    second_engineer(&mut w, 1);
    let repair = Command::Repair {
        organization: 1,
        piece: site_of(&w),
    };
    w.apply(1, repair).unwrap();
    let (goal, _) = construct_goal(&mut p, &w, &[]);
    let key = goal.key.clone();
    p.release(Member::Organization(0));
    p.serve(Member::Organization(1), key.clone());
    assert_eq!(chooses(&mut p, &w, vec![goal]), []);
    assert_eq!(p.serving_of(0), None);
    assert_eq!(p.serving_of(1), Some(&key));
}

/// [`builder`] with a regiment of player 1's able to fight at
/// `organizations[2]` and player 2's in the same half, all worth 50 but the
/// engineer.
fn contested() -> World {
    let mut w = builder();
    rate(&mut w, "soldier", 50.0);
    let mut escort = testing::raised_company(&mut w, 1);
    escort.place([12.0, 30.0], [0.0, 1.0]);
    w.add_organization(&escort);
    w
}

/// A goal to build a bunker at `[20, 20]` in the left half, by `workers`,
/// wanting `target` strength.
fn building_goal(workers: Vec<usize>, target: Option<f32>) -> Goal {
    Goal {
        key: Key::Construct(0),
        priority: 1000.0,
        cost: 0.0,
        work: Work::Sent {
            order: Command::Build {
                organization: workers[0],
                template: "bunker".into(),
                at: [20.0, 20.0],
                facing: [0.0, 1.0],
            },
            workers,
            region: 0,
            busy: Vec::new(),
            bonus: 0.0,
            strength: target.map(|target| Wanted {
                target,
                enough: target * 2.0,
                exponent: 2.0,
                over: 4.0,
                given: 0.0,
                allied: 0.0,
            }),
        },
    }
}

/// `picture`'s combat value of the organizations `set`.
fn values(w: &World, set: &[usize]) -> f32 {
    set.iter().map(|&r| w.current_value(r)).sum()
}

// computer-players#construct-escorts
#[test]
fn a_construct_goal_in_a_contested_region_is_worth_more_with_strength_on_it() {
    let w = contested();
    let (alone, both) = (values(&w, &[0]), values(&w, &[0, 2]));
    assert!(alone < both);
    let worth = |target: f32, set: &[usize]| {
        let mut ego = mood();
        ego.goal_engine.travel_time.travel_time_exponent = 0.0;
        let mut memory = Vec::new();
        let picture = super::picture::Picture::new(&w, 1, &mut memory);
        let set: Vec<Member> = set.iter().map(|&r| Member::Organization(r)).collect();
        let goal = building_goal(vec![0], Some(target));
        super::choosing::worth_with(&planner(vec![ego]), &picture, vec![goal], 0, &set)
    };
    let near = |a: f32, b: f32| assert!((a - b).abs() < 0.01 * b.max(0.01), "{a} {b}");
    // A builder counts in full, and at least a little.
    near(
        worth(both * 2.0, &[0]),
        1000.0 * libm::powf(alone.max(0.01) / (both * 2.0), 2.0),
    );
    near(worth(both * 2.0, &[0, 2]), 250.0);
    near(worth(both, &[0, 2]), 1000.0);
    near(worth(both / 2.0, &[0, 2]), 4000.0);
    // No escort makes up for having nobody to build.
    assert_eq!(worth(both, &[2]), 0.0);
}

// computer-players#construct-escorts
#[test]
fn building_wants_strength_only_where_the_enemy_has_influence() {
    let mut w = contested();
    let wanted = |w: &World, off: bool| {
        let mut ego = mood();
        ego.goal_engine
            .defend_construct_goal_cv
            .disable_construct_goal_defense = off;
        ego.goal_engine.offensive_cv.min_cv_to_assign = 1e6;
        let mut memory = Vec::new();
        let picture = super::picture::Picture::new(w, 1, &mut memory);
        let advantage = ego.goal_engine.offensive_cv.cv_advantage_target;
        let wanted = super::fighting::escort_wanted(&ego, &picture, 0).map(|s| s.target);
        (wanted, picture.enemy[0] * advantage)
    };
    let (target, enemy) = wanted(&w, false);
    assert!(enemy > 0.0);
    assert_eq!(target, Some(enemy));
    assert_eq!(wanted(&w, true).0, None);
    w.organizations[1].owner = 1;
    assert_eq!(wanted(&w, false).0, None);
}

/// Who serves `goal` once `p` has shared player 1's units out for it, in
/// order, and the orders it gives.
fn joins(p: &mut Planner, w: &World, goal: Goal) -> (Vec<usize>, Vec<Command>) {
    let key = goal.key.clone();
    let orders = chooses(p, w, vec![goal]);
    let on = (0..w.organizations.len()).filter(|&r| p.serving_of(r) == Some(&key));
    (on.collect(), orders)
}

// computer-players#escort-orders
#[test]
fn an_escort_is_given_the_builders_order_as_one_group() {
    let mut w = contested();
    let goal = building_goal(vec![0], Some(values(&w, &[0, 2])));
    let Work::Sent { order, .. } = goal.work.clone() else {
        unreachable!()
    };
    let group = testing::group(vec![order.clone(), order.to_organization(2).unwrap()]);
    let mut p = planner(vec![mood()]);
    let (on, orders) = joins(&mut p, &w, goal.clone());
    assert_eq!((on, &orders[..]), (vec![0, 2], &[group.clone()][..]));
    // It can't build, so moves to the spot.
    w.apply(1, orders[0].clone()).unwrap();
    assert!(w.organizations[0].task.build.is_some());
    assert!(w.organizations[2].task.build.is_none());
    let to = w.destination(2);
    assert!(crate::within(to, [20.0, 20.0], 20.0) && to != w.centre(2));
    // It's ordered again at the next plan, a target given it or not.
    p.fighting
        .tell(2, Told::Target(Some(Piece::Organization(1))));
    assert_eq!(joins(&mut p, &w, goal).1, [group]);
}

// computer-players#escorts-kept
#[test]
fn an_escort_joins_only_for_strength_but_stays_on_once_its_not_needed() {
    let w = contested();
    let mut p = planner(vec![mood()]);
    assert_eq!(joins(&mut p, &w, building_goal(vec![0], None)).0, [0]);
    let wanting = building_goal(vec![0], Some(values(&w, &[0, 2])));
    assert_eq!(joins(&mut p, &w, wanting).0, [0, 2]);
    assert_eq!(joins(&mut p, &w, building_goal(vec![0], None)).0, [0, 2]);
}

// computer-players#escort-units
#[test]
fn neither_ships_nor_units_worth_nothing_in_a_fight_are_escorts() {
    let mut w = contested();
    let goal = building_goal(vec![0], Some(1000.0));
    for u in w.organizations[2].units.clone() {
        w.units[u].domain = map::Domain::Naval;
    }
    assert_eq!(joins(&mut planner(vec![mood()]), &w, goal.clone()).0, [0]);
    let mut w = contested();
    w.rules.combat_profiles.clear();
    assert_eq!(values(&w, &[2]), 0.0);
    assert_eq!(joins(&mut planner(vec![mood()]), &w, goal).0, [0]);
}

/// What `goal` is worth to `ego` with each of the first of `on` on it, then
/// the first two, and so on.
fn worths(ego: &Ego, w: &World, goal: &Goal, on: &[Member]) -> Vec<f32> {
    let p = planner(vec![ego.clone()]);
    let mut memory = Vec::new();
    let picture = super::picture::Picture::new(w, 1, &mut memory);
    (0..=on.len())
        .map(|n| super::choosing::worth_with(&p, &picture, vec![goal.clone()], 0, &on[..n]))
        .collect()
}

// computer-players#air-attack-worth
#[test]
fn each_further_plane_on_an_air_attack_adds_less() {
    use crate::airfields::tests::BASE;
    let w = airfield(60.0);
    let goal = Goal {
        key: Key::AirAttack(Piece::Building(2)),
        priority: 100.0,
        cost: 0.0,
        work: Work::AirAttack {
            target: Piece::Building(2),
            at: [80.0, 50.0],
            seen: true,
        },
    };
    let planes = [0, 1].map(|berth| Member::Plane { base: BASE, berth });
    let mut ego = mood();
    assert_eq!(worths(&ego, &w, &goal, &planes), [0.0, 100.0, 150.0]);
    let air = &mut ego.goal_engine.combat.air_attacks;
    air.extra_planes_multiplier_max = 3.0;
    assert_eq!(worths(&ego, &w, &goal, &planes), [0.0, 100.0, 200.0]);
}

// computer-players#builder-factor
#[test]
fn each_further_builder_on_a_repair_adds_less() {
    let mut w = contested();
    second_engineer(&mut w, 1);
    w.buildings[0].health = 50.0;
    let goal = Goal {
        key: Key::Repair(0),
        priority: 100.0,
        cost: 0.0,
        work: Work::Repair {
            piece: Piece::Building(0),
            at: w.buildings[0].position,
        },
    };
    let mut ego = mood();
    ego.goal_engine.travel_time.travel_time_exponent = 0.0;
    ego.goal_engine.construction.construct_max_multiplier = 3.0;
    let builders = [0, 1].map(Member::Organization);
    assert_eq!(worths(&ego, &w, &goal, &builders), [0.0, 100.0, 200.0]);
}

// computer-players#bombard-worth
#[test]
fn a_bombard_goals_worth_adds_up_its_bombarders() {
    let w = bunker_mortar_and_house(50.0, [50.0, 10.0]);
    let on = [Member::Building(1), Member::Organization(0)];
    let [none, one, two] = worths(&mood(), &w, &shell_house(1.0), &on)[..] else {
        unreachable!()
    };
    assert_eq!(none, 0.0);
    assert!(one > 0.0 && two > one);
    let alone = worths(&mood(), &w, &shell_house(1.0), &on[1..])[1];
    assert!(
        (two - one - alone).abs() < 0.01 * two,
        "{one} {alone} {two}"
    );
}

// computer-players#units-shared-again
#[test]
fn a_builder_left_over_joins_a_construct_goal_that_gains_by_it() {
    let mut w = contested();
    second_engineer(&mut w, 1);
    let joined = |most: f32| {
        let mut ego = mood();
        ego.goal_engine.construction.construct_max_multiplier = most;
        joins(&mut planner(vec![ego]), &w, building_goal(vec![0, 1], None)).0
    };
    assert!(!joined(1.0).contains(&1));
    assert!(joined(3.0).contains(&1));
}

/// [`strips`] with a regiment of player 1's at each end, each on a fight
/// at the other end, `attack` or not, and a mood by which how far they
/// have to go counts.
fn crossed(attack: bool) -> (World, Planner, Vec<Goal>) {
    let w = strips(&[1, 1], &[(0, 5.0), (3, 7.0)]);
    let mut ego = mood();
    let far = w.regions.travel(0)[3];
    ego.goal_engine.travel_time.max_travel_time = 2.0 * far / w.unhurried_speed(0);
    ego.goal_engine.combat.linked_region_distance = 0;
    let goals = vec![fight(3, attack, 1000.0, &w), fight(0, attack, 900.0, &w)];
    let mut p = planner(vec![ego]);
    for (r, goal) in goals.iter().enumerate() {
        p.serve(Member::Organization(r), goal.key.clone());
    }
    (w, p, goals)
}

// computer-players#unit-trades
#[test]
fn units_each_nearer_the_others_goal_are_swapped() {
    let (w, p, goals) = crossed(false);
    let serving = shared_out(&p, &w, goals);
    let on = |r: usize| serving.get(&Member::Organization(r));
    assert_eq!(
        [on(0), on(1)],
        [Some(&Key::Defend(0)), Some(&Key::Defend(3))]
    );
}

// computer-players#units-not-traded
#[test]
fn units_locked_on_to_their_attacks_arent_swapped() {
    for (ordered, on) in [(false, [0, 3]), (true, [3, 0])] {
        let (w, mut p, goals) = crossed(true);
        if ordered {
            p.fighting
                .told([(0, Told::Orders), (1, Told::Orders)].into());
        }
        let serving = shared_out(&p, &w, goals);
        for (r, region) in on.into_iter().enumerate() {
            let served = serving.get(&Member::Organization(r));
            assert_eq!(served, Some(&Key::Attack(region)), "{ordered}");
        }
    }
}

// computer-players#units-not-traded
#[test]
fn an_explore_goal_takes_no_second_explorer() {
    let mut w = fogged_allies();
    // Each further one is better at it than the last.
    for r in 0..w.organizations.len() {
        w.organizations[r].owner = 1;
        w.organizations[r].speed *= 1.0 + r as f32;
    }
    let mut p = planner(vec![exploring_mood()]);
    p.thought(&w, 1);
    let on = (0..w.organizations.len())
        .filter(|&r| p.serving_of(r) == Some(&Key::Explore(0)))
        .count();
    assert!(w.organizations.len() > 1);
    assert_eq!(on, 1);
}

// computer-players#own-thing-handed-over
#[test]
fn a_building_to_give_away_goes_to_a_goal_that_gains_more_by_it() {
    let w = bunker_mortar_and_house(50.0, [50.0, 10.0]);
    let shelling = Key::Bombard(Piece::Building(0));
    let bunker = Member::Building(1);
    let served = |give: f32| {
        let mut p = planner(vec![mood()]);
        // It has the one bombarder it wants.
        p.serve(Member::Organization(0), shelling.clone());
        let serving = shared_out(&p, &w, vec![give_bunker(give), shell_house(1.0)]);
        serving.get(&bunker).cloned()
    };
    assert_eq!(served(10.0), Some(shelling.clone()));
    assert_eq!(served(1e9), Some(Key::GiveThing(3, Piece::Building(1))));
}

/// A goal of `priority` to give the bunker of [`bunker_mortar_and_house`]
/// away.
fn give_bunker(priority: f32) -> Goal {
    Goal {
        key: Key::GiveThing(3, Piece::Building(1)),
        priority,
        cost: 0.0,
        work: Work::GiveThing {
            to: 3,
            piece: Piece::Building(1),
            member: Some(Member::Building(1)),
        },
    }
}

/// A mood it takes great strength to have shelling worth its priority.
fn shells_weakly() -> Ego {
    let mut ego = mood();
    ego.goal_engine.combat.bombardement.balancing_constant = 1000.0;
    ego
}

/// What shelling the house for 1000 comes to with the bunker and the mortar
/// on it, and with each of them alone.
fn shelling_worths(w: &World) -> [f32; 3] {
    let (bunker, mortar) = (Member::Building(1), Member::Organization(0));
    let p = planner(vec![shells_weakly()]);
    let mut memory = Vec::new();
    let picture = super::picture::Picture::new(w, 1, &mut memory);
    [&[bunker, mortar][..], &[bunker], &[mortar]]
        .map(|set| super::choosing::worth_with(&p, &picture, vec![shell_house(1000.0)], 0, set))
}

// computer-players#unit-specific-goals
#[test]
fn a_goal_whose_building_is_given_away_gets_no_other_turn() {
    let mut w = bunker_mortar_and_house(50.0, [50.0, 10.0]);
    // Better at it than the bunker, so the goal would gain by it.
    testing::rate(&mut w, "soldier", 100.0);
    let shelling = Key::Bombard(Piece::Building(0));
    let [_, bunker, _] = shelling_worths(&w);
    let give = bunker + 1.0;
    let mut p = planner(vec![shells_weakly()]);
    p.serve(Member::Building(1), shelling);
    let serving = shared_out(&p, &w, vec![shell_house(1000.0), give_bunker(give)]);
    let given = Key::GiveThing(3, Piece::Building(1));
    assert_eq!(serving.get(&Member::Building(1)), Some(&given));
    // Settled and worth nothing now, it doesn't look for the mortar.
    assert_eq!(serving.get(&Member::Organization(0)), None);
}

// computer-players#unit-specific-goals
#[test]
fn a_goal_whose_building_is_given_away_keeps_its_place() {
    let w = bunker_mortar_and_house(50.0, [50.0, 10.0]);
    let shelling = Key::Bombard(Piece::Building(0));
    let [both, _, mortar] = shelling_worths(&w);
    let mut p = planner(vec![shells_weakly()]);
    p.serve(Member::Building(1), shelling.clone());
    p.serve(Member::Organization(0), shelling.clone());
    // The fight comes between what the shelling was worth and what's left,
    // and would have the mortar if that were ranked below it.
    let mut between = fight(0, false, (both + mortar) / 2.0, &w);
    if let Work::Force { strength, .. } = &mut between.work {
        // It gains little by it, less than the shelling would lose.
        (strength.target, strength.enough) = (1e4, 1e4);
    }
    let goals = vec![shell_house(1000.0), give_bunker(both), between];
    let serving = shared_out(&p, &w, goals);
    let given = Key::GiveThing(3, Piece::Building(1));
    assert_eq!(serving.get(&Member::Building(1)), Some(&given));
    assert_eq!(serving.get(&Member::Organization(0)), Some(&shelling));
}

// computer-players#goal-worth
#[test]
fn a_goal_yet_to_be_settled_is_weighed_again_when_its_building_is_given_away() {
    let mut w = bunker_mortar_and_house(50.0, [50.0, 10.0]);
    testing::rate(&mut w, "bunker", 100.0);
    let shelling = Key::Bombard(Piece::Building(0));
    let [_, bunker, mortar] = shelling_worths(&w);
    assert!(mortar < bunker);
    let mut p = planner(vec![shells_weakly()]);
    p.serve(Member::Building(1), shelling.clone());
    let serving = shared_out(&p, &w, vec![shell_house(1000.0), give_bunker(1e9)]);
    // The mortar gains it something over nothing, though not over the bunker.
    assert_eq!(serving.get(&Member::Organization(0)), Some(&shelling));
}

// computer-players#escort-units
#[test]
fn a_builder_is_found_behind_a_regiment_on_a_goal_ranked_above() {
    let mut w = contested();
    // The engineer comes after the regiment.
    let (first, last) = (w.organizations[0].units[0], w.organizations[2].units[0]);
    let engineer = w.units[first].fighter.clone();
    w.units[first].fighter = w.units[last].fighter.clone();
    w.units[last].fighter = engineer;
    let mut p = serving(&[0, 2], Key::Defend(0));
    let goal = building_goal(vec![2], None);
    let key = goal.key.clone();
    chooses(&mut p, &w, vec![fight(0, false, 1500.0, &w), goal]);
    assert_eq!(p.serving_of(0), Some(&Key::Defend(0)));
    assert_eq!(p.serving_of(2), Some(&key));
}

// computer-players#builders-sent
#[test]
fn a_second_builder_joining_for_strength_builds_too() {
    let mut w = contested();
    second_engineer(&mut w, 1);
    let goal = building_goal(vec![0, 1], Some(1e6));
    let (on, orders) = joins(&mut planner(vec![mood()]), &w, goal);
    assert_eq!(on, [0, 1, 2]);
    w.apply(1, orders[0].clone()).unwrap();
    let build = |r: usize| w.organizations[r].task.build.is_some();
    assert_eq!([0, 1, 2].map(build), [true, true, false]);
}

// computer-players#escorts-kept
#[test]
fn a_builder_cant_be_taken_once_its_site_is_placed() {
    let mut p = planner(vec![builds_only()]);
    let w = abandoned_site(&mut p);
    let (goal, _) = construct_goal(&mut p, &w, &[]);
    let key = goal.key.clone();
    p.serve(Member::Organization(0), key.clone());
    let mut other = building_goal(vec![0], None);
    other.key = Key::Construct(1);
    other.priority = 1e6;
    chooses(&mut p, &w, vec![other, goal]);
    assert_eq!(p.serving_of(0), Some(&key));
}

#[test]
fn it_builds_the_next_best_building_where_the_best_has_no_spot() {
    let mut w = builder();
    let u = w.organizations[0].units[0];
    let engineer = w.units[u].fighter.as_mut().unwrap();
    engineer.builds.insert(0, Id::from("tower"));
    let mut ego = likes_bunkers();
    likes(&mut ego, "tower", 1000.0);
    // A tower, liked best, has nowhere it could stand.
    let orders = planner(vec![ego.clone()]).thought(&w, 1);
    let built = |orders: &[Command], template: &str| {
        (orders.iter()).any(|o| matches!(o, Command::Build { template: t, .. } if t == template))
    };
    assert!(built(&orders, "bunker"), "{orders:?}");
    let site = w.rules.buildable[&Id::from("bunker")].clone();
    w.rules.buildable.insert(Id::from("tower"), site);
    let orders = planner(vec![ego]).thought(&w, 1);
    assert!(built(&orders, "tower"), "{orders:?}");
}

#[test]
fn its_construct_goal_works_on_the_site_it_settled_on_rather_than_building_again() {
    let mut ego = likes_bunkers();
    // Repairs, which would work on the site too, are left out.
    ego.goal_engine.goal_priority.push(GoalPriority {
        goal_ids: Some(Id::from("REPAIR")),
        minimum: f32::MAX,
        ..Default::default()
    });
    let mut p = planner(vec![ego]);
    let w = abandoned_site(&mut p);
    let orders = p.thought(&w, 1);
    assert!(!builds(&orders), "{orders:?}");
    let repair = Command::Repair {
        organization: 0,
        piece: site_of(&w),
    };
    assert!(orders.contains(&repair), "{orders:?}");
}

// computer-players#construct-goal-cost, computer-players#unpaid-goal
#[test]
fn its_construct_goal_costs_the_full_price_while_its_site_goes_up() {
    let mut ego = builds_only();
    ego.goal_engine.resource_management.saving_time_limit = 3600.0;
    let mut p = planner(vec![ego]);
    let mut w = abandoned_site(&mut p);
    earns(&mut w);
    let bunker = w.rules.economies.entry(Id::from("bunker")).or_default();
    bunker.cost.set("money", 250.0);
    let (goal, _) = construct_goal(&mut p, &w, &[]);
    assert_eq!(goal.cost, 250.0);
    let research = Goal {
        key: Key::Research(Id::from("radar")),
        priority: 1.0,
        cost: 50.0,
        work: Work::Orders(vec![Command::Stop { organization: 1 }]),
    };
    let repair = Command::Repair {
        organization: 0,
        piece: site_of(&w),
    };
    let mut given = |money| {
        w.set_stockpile(1, money);
        let orders = chooses(&mut p, &w, vec![goal.clone(), research.clone()]);
        assert_eq!(p.serving_of(0), Some(&goal.key));
        (orders.contains(&repair), orders.len())
    };
    // It's saved for, so nothing below it is paid for either.
    assert_eq!(given(249.0), (false, 0));
    // What it takes is gone from what's left for those below it.
    assert_eq!(given(299.0), (true, 1));
    assert_eq!(given(300.0), (true, 2));
}

// computer-players#idle-for-money, computer-players#settlement-reserved-resources
#[test]
fn its_construct_goal_is_idle_while_the_price_of_its_site_is_out_of_reach() {
    let constructs = |p: &mut Planner, w: &World| {
        let mut memory = Vec::new();
        let picture = super::picture::Picture::new(w, 1, &mut memory);
        let goals = super::economy::goals(p, &picture);
        goals.iter().any(|g| matches!(g.key, Key::Construct(_)))
    };
    // Only the site of a centre can count on what's held back for settling.
    for (centre, enough) in [("bunker", 100.0), ("house", 300.0)] {
        let mut p = planner(vec![reserving(builds_only())]);
        let mut w = abandoned_site(&mut p);
        w.rules.zones.centres = [(centre.into(), "town".into())].into();
        mark(&mut w, 900, [60.0, 60.0]);
        w.time = 50.0;
        w.set_stockpile(1, enough - 1.0);
        assert!(!constructs(&mut p, &w), "{centre}");
        w.set_stockpile(1, enough);
        assert!(constructs(&mut p, &w), "{centre}");
    }
}

#[test]
fn a_build_flare_raises_building_but_not_work_on_its_site() {
    let mut ego = likes_bunkers();
    ego.goal_engine.goal_priority.push(GoalPriority {
        goal_ids: Some(Id::from("CONSTRUCT")),
        minimum: 1000.0,
        ..Default::default()
    });
    // Repairs, which would work on the site too, are left out.
    ego.goal_engine.goal_priority.push(GoalPriority {
        goal_ids: Some(Id::from("REPAIR")),
        minimum: f32::MAX,
        ..Default::default()
    });
    let mut p = planner(vec![ego]);
    let mut w = builder();
    let here = crate::FlareAim::Place([20.0, 20.0]);
    w.apply(1, flare("team_build", None, here)).unwrap();
    let orders = p.thought(&w, 1);
    let Some(build) = orders.iter().find(|o| matches!(o, Command::Build { .. })) else {
        panic!("{orders:?}");
    };
    w.apply(1, build.clone()).unwrap();
    testing::run_until(&mut w, 30.0, |w| w.buildings.iter().any(|b| b.constructing));
    w.apply(1, Command::Stop { organization: 0 }).unwrap();
    testing::run(&mut w, 31.0);
    let orders = p.thought(&w, 1);
    let repair = Command::Repair {
        organization: 0,
        piece: site_of(&w),
    };
    assert!(!orders.contains(&repair), "{orders:?}");
    assert!(!builds(&orders), "{orders:?}");
}

/// [`testing::skirmish`] in halves, fogged, with player 1 sent to attack
/// the half player 2's rifleman is in, which it can't see.
fn unseen_enemy() -> (World, Planner) {
    let mut w = testing::skirmish();
    halves(&mut w);
    let sight = data::Sight {
        range: 5.0,
        remote: 0.0,
    };
    w.rules.sights.insert(Id::from("squad"), sight);
    w.set_fog(data::FogSetting::Explored);
    w.tick();
    assert!(!w.sees_units(1)[1]);
    rate(&mut w, "soldier", 50.0);
    let mut p = planner(vec![mood()]);
    p.serve(Member::Organization(0), Key::Attack(0));
    (w, p)
}

#[test]
fn reacting_sets_units_on_enemies_near_their_fight_seen_or_not() {
    let (w, mut p) = unseen_enemy();
    let orders = super::fighting::react(&mut p, &w, 1);
    assert_eq!(orders, [testing::pursue(0, 1)]);
}

/// A battle between player 1's and 2's lone riflemen, each worth 50, on a
/// map in four strips from low x to high, with where each stands: its strip
/// and how far up it.
fn strips(owners: &[u32], at: &[(usize, f32)]) -> World {
    let soldier = testing::soldier(vec![testing::rifle(12.0, 10.0)]);
    let mut w = testing::battle(owners, vec![soldier; owners.len()], testing::at_war());
    let wide = w.pathing.size() / 4.0;
    let strip = |g: usize| Region {
        centre: [(g as f32 + 0.5) * wide, wide * 2.0],
        neighbours: (g.saturating_sub(1)..=(g + 1).min(3))
            .filter(|&n| n != g)
            .map(|n| (n, wide))
            .collect(),
        island: None,
    };
    w.regions = Arc::new(Regions::laid_out(&w.pathing, (0..4).map(strip).collect()));
    for (u, &(g, y)) in at.iter().enumerate() {
        testing::shift(&mut w, u, [(g as f32 + 0.5) * wide, y]);
        assert_eq!(w.regions.at(w.centre(u)), Some(g));
    }
    rate(&mut w, "soldier", 50.0);
    w
}

/// A planner whose `units` all serve `key`.
fn serving(units: &[usize], key: Key) -> Planner {
    let mut p = planner(vec![mood()]);
    for &r in units {
        p.serve(Member::Organization(r), key.clone());
    }
    p
}

/// What `p`'s units are ordered at a reacting think, by unit.
fn reacts(p: &mut Planner, w: &World) -> Vec<Command> {
    let mut orders = super::fighting::react(p, w, 1);
    orders.sort_by_key(|o| o.organization());
    orders
}

/// Has the organizations at `a` and `b` fight each other.
fn fights(w: &mut World, a: usize, b: usize) {
    w.organizations[a].engaged = vec![Piece::Organization(b)];
    w.organizations[b].engaged = vec![Piece::Organization(a)];
}

// computer-players#attack-goal-targets
#[test]
fn an_attack_takes_on_enemies_stronger_than_it_but_a_defence_only_those_fighting() {
    let mut w = strips(&[1, 2, 2, 1], &[(0, 5.0), (0, 20.0), (0, 35.0), (3, 5.0)]);
    let react = |w: &World, key: Key| reacts(&mut serving(&[0], key), w);
    assert_eq!(react(&w, Key::Attack(0)).len(), 1);
    assert_eq!(react(&w, Key::Defend(0)), []);
    fights(&mut w, 1, 3);
    // Engaged by enough already, it takes no more than its strength wants.
    assert_eq!(react(&w, Key::Defend(0)), [testing::pursue(0, 1)]);
}

// computer-players#attack-goal-targets
#[test]
fn an_attack_gives_targets_only_to_free_units_by_its_region_and_orders_none_back() {
    let mut w = strips(
        &[1, 1, 1, 2, 2],
        &[(0, 5.0), (1, 5.0), (2, 5.0), (0, 20.0), (0, 35.0)],
    );
    let ours = [0, 1, 2];
    let orders = reacts(&mut serving(&ours, Key::Attack(0)), &w);
    let given: Vec<_> = orders.iter().filter_map(|o| o.organization()).collect();
    assert_eq!(given, [0, 1], "{orders:?}");
    // One in a fight goes on with it, on either side of it.
    w.organizations[4].engaged = vec![Piece::Organization(0)];
    let mut p = serving(&ours, Key::Attack(0));
    let orders = reacts(&mut p, &w);
    let given: Vec<_> = orders.iter().filter_map(|o| o.organization()).collect();
    assert_eq!(given, [1], "{orders:?}");
    // With no enemy left, those with targets of before aren't called back.
    w.organizations[4].engaged.clear();
    for e in [3, 4] {
        w.units[e].died = Some(0.0);
    }
    assert_eq!(reacts(&mut p, &w), []);
}

// computer-players#attack-goal-targets
#[test]
fn an_attack_goes_first_for_what_it_is_to_attack_wherever_it_is() {
    // Four of its own by an enemy, and what it's to attack far off.
    let at = [(0, 5.0), (0, 6.0), (0, 7.0), (0, 8.0), (0, 20.0), (3, 5.0)];
    let mut w = strips(&[1, 1, 1, 1, 2, 2], &at);
    let ours = [0, 1, 2, 3];
    let mut goal = fight(0, true, 1.0, &w);
    let super::planner::Work::Force { approach, .. } = &mut goal.work else {
        unreachable!()
    };
    *approach = super::planner::Approach::Onto(Piece::Organization(5));
    let react = |w: &World, goal: &Goal| {
        let mut p = serving(&ours, goal.key.clone());
        p.work_on(goal.key.clone(), goal.work.clone());
        (reacts(&mut p, w).iter())
            .map(|o| match o {
                Command::Pursue { enemy, .. } => *enemy,
                _ => panic!("{o:?}"),
            })
            .collect::<Vec<_>>()
    };
    let [near, far] = [4, 5].map(Piece::Organization);
    // Its 50 is outweighed 1.5 times by two of them.
    let count = |given: &[Piece], of: Piece| given.iter().filter(|&&p| p == of).count();
    let given = react(&w, &goal);
    assert_eq!((count(&given, far), count(&given, near)), (2, 2));
    // Dead, it leaves the rest to share out.
    w.units[5].died = Some(0.0);
    let given = react(&w, &goal);
    assert_eq!((count(&given, far), count(&given, near)), (0, 2));
    // One goal on the thing itself gives nothing then.
    let mut p = serving(&ours, Key::AttackThing(far));
    assert_eq!(reacts(&mut p, &w), []);
}

// computer-players#attack-goal-targets
#[test]
fn a_flared_thing_goes_first_seen_or_not_unless_its_no_enemys() {
    // The thing outranked by one that crossed a tile since.
    let mut w = strips(&[1, 2, 2], &[(0, 5.0), (0, 20.0), (0, 35.0)]);
    w.organizations[1].crossed = 5.0;
    let flared = Piece::Organization(2);
    for (owner, target) in [(2, 2), (1, 1), (3, 1)] {
        w.organizations[2].owner = owner;
        let mut p = serving(&[0], Key::AttackThing(flared));
        assert_eq!(reacts(&mut p, &w), [testing::pursue(0, target)]);
    }
}

// computer-players#reaction-targets
#[test]
fn enemies_take_units_until_they_are_outweighed_counting_what_engages_them() {
    let at = [
        (0, 5.0),
        (0, 7.0),
        (0, 9.0),
        (0, 20.0),
        (0, 40.0),
        (3, 45.0),
    ];
    let mut w = strips(&[1, 1, 1, 2, 2, 1], &at);
    let react = |w: &World| reacts(&mut serving(&[0, 1, 2], Key::Attack(0)), w);
    // The last made goes first. An enemy matched exactly isn't outweighed,
    // so it takes the two nearest it, and the other what's left.
    let pursue = testing::pursue;
    assert_eq!(react(&w), [pursue(0, 3), pursue(1, 4), pursue(2, 4)]);
    // One already engaged by as much wants only one more.
    w.organizations[5].engaged = vec![Piece::Organization(4)];
    assert_eq!(react(&w), [pursue(0, 3), pursue(1, 3), pursue(2, 4)]);
}

// computer-players#reaction-targets
#[test]
fn an_enemy_none_can_attack_taken_first_leaves_them_all_without_a_target() {
    let mut w = strips(&[1, 1, 2, 2], &[(0, 5.0), (0, 7.0), (0, 20.0), (0, 40.0)]);
    let tank = |w: &mut World, u: usize| {
        w.units[u].fighter.as_mut().unwrap().flags = vec![Id::from("tank")];
    };
    let mut other = w.clone();
    tank(&mut w, 3);
    for key in [Key::Attack(0), Key::Defend(0)] {
        let mut p = serving(&[0, 1], key);
        assert_eq!(reacts(&mut p, &w), []);
        // Nor do they count as left over.
        assert_eq!(p.fighting.had(0), None);
    }
    // Taken last, it leaves the first what it took.
    tank(&mut other, 2);
    let orders = reacts(&mut serving(&[0, 1], Key::Attack(0)), &other);
    assert_eq!(orders, [testing::pursue(0, 3), testing::pursue(1, 3)]);
}

// computer-players#candidate-order
#[test]
fn enemies_take_turns_by_region_then_those_that_move_then_the_latest_to_cross_a_tile() {
    let first = |w: &World| match reacts(&mut serving(&[0], Key::Attack(1)), w)[..] {
        [Command::Pursue { enemy, .. } | Command::MoveOnto { piece: enemy, .. }] => enemy,
        ref orders => panic!("{orders:?}"),
    };
    let mut w = strips(&[1, 2, 2], &[(1, 5.0), (1, 20.0), (1, 40.0)]);
    let at = w.centre(2);
    w.add_buildings(&[testing::building(90, 2, [at[0], 55.0])]);
    assert_eq!(first(&w), Piece::Organization(2));
    w.organizations[1].crossed = 5.0;
    assert_eq!(first(&w), Piece::Organization(1));
    let next_door = 2.5 * w.pathing.size() / 4.0;
    // Of what can't move, the latest placed.
    let mut stood = w.clone();
    for u in [1, 2] {
        stood.units[u].speed_max = 0.0;
    }
    assert_eq!(first(&stood), Piece::Organization(1));
    stood.buildings[0].created = 9.0;
    assert_eq!(first(&stood), Piece::Building(0));
    // One in the goal's own region goes before those next door, a building
    // too.
    for u in [1, 2] {
        testing::shift(&mut w, u, [next_door, 10.0 * u as f32]);
    }
    assert_eq!(first(&w), Piece::Building(0));
}

#[test]
fn a_regiment_notes_when_it_crosses_onto_another_tile() {
    let mut w = strips(&[1, 2], &[(0, 5.0), (3, 40.0)]);
    testing::run(&mut w, 1.0);
    let [x, y] = w.centre(0);
    let to = [x, y + 20.0];
    let go = Command::Move {
        organization: 0,
        to,
        facing: None,
    };
    w.apply(1, go).unwrap();
    testing::run(&mut w, 5.0);
    assert!(w.organizations[0].crossed > 0.0);
    assert_eq!(w.organizations[1].crossed, 0.0);
}

// computer-players#defend-goal-targets
#[test]
fn a_defence_sends_those_left_over_to_its_region_only_if_they_stand_outside_it() {
    let w = strips(&[1, 1, 2], &[(0, 5.0), (1, 5.0), (3, 5.0)]);
    // The enemy's further off than any it takes on.
    let mut p = serving(&[0, 1], Key::Defend(0));
    let mut goal = fight(0, false, 1.0, &w);
    let place = [10.0, 30.0];
    let super::planner::Work::Force { to, .. } = &mut goal.work else {
        unreachable!()
    };
    *to = place;
    p.work_on(goal.key.clone(), goal.work);
    let go = Command::Move {
        organization: 1,
        to: place,
        facing: None,
    };
    assert_eq!(reacts(&mut p, &w), std::slice::from_ref(&go));
    assert_eq!([0, 1].map(|r| p.fighting.had(r)), [Some(&Told::Orders); 2]);
    // On its way anywhere, it's left to it.
    let mut w = w;
    w.apply(1, go).unwrap();
    testing::run(&mut w, 0.5);
    assert!(w.units[1].moving());
    assert_eq!(reacts(&mut p, &w), []);
}

// computer-players#defend-goal-targets
#[test]
fn a_defence_gives_fighting_units_targets_only_with_no_free_one_left_over() {
    let at = [(0, 5.0), (0, 7.0), (0, 20.0), (0, 40.0)];
    let mut w = strips(&[1, 1, 2, 2], &at);
    fights(&mut w, 0, 2);
    // The free one goes for the other enemy, which it only matches, so the
    // one fighting is given it too.
    let orders = reacts(&mut serving(&[0, 1], Key::Defend(0)), &w);
    assert_eq!(orders, [testing::pursue(0, 3), testing::pursue(1, 3)]);
    // Without that one, the enemy it fights wants the free one, and a
    // second is left over.
    let at = [(0, 5.0), (0, 7.0), (0, 9.0), (0, 20.0)];
    let mut w = strips(&[1, 1, 1, 2], &at);
    fights(&mut w, 0, 3);
    let orders = reacts(&mut serving(&[0, 1, 2], Key::Defend(0)), &w);
    assert_eq!(orders, [testing::pursue(2, 3)]);
}

// computer-players#same-target, computer-players#order-at-send
#[test]
fn a_unit_given_the_target_it_had_gets_no_order_until_it_has_none() {
    let w = strips(&[1, 2], &[(0, 5.0), (0, 20.0)]);
    let mut p = serving(&[0], Key::Attack(0));
    let pursue = [testing::pursue(0, 1)];
    assert_eq!(reacts(&mut p, &w), pursue);
    assert_eq!(reacts(&mut p, &w), []);
    // One it would refuse now is given all the same, since it may not by
    // the time the order goes out.
    let mut deaf = w.clone();
    deaf.units[0].aloft = true;
    assert!(deaf.check(1, &pursue[0]).is_err());
    let mut q = serving(&[0], Key::Attack(0));
    assert_eq!(reacts(&mut q, &deaf), pursue);
    assert_eq!(reacts(&mut q, &w), []);
    // Its goal's planning orders, or another goal, take it away.
    p.fighting.tell(0, Told::Orders);
    assert_eq!(reacts(&mut p, &w), pursue);
    p.serve(Member::Organization(0), Key::Attack(1));
    assert_eq!(reacts(&mut p, &w), pursue);
}

// computer-players#same-target
#[test]
fn choosing_a_new_place_to_recover_takes_a_units_target_away() {
    let (mut w, _, ours) = losing_fight(mood());
    for o in &mut w.organizations {
        o.engaged.clear();
    }
    let target = Piece::Organization(w.organizations.len() - 1);
    let mut p = serving(&[ours], Key::Defend(0));
    let recover = |p: &mut Planner, w: &World| {
        super::fighting::recover_order(p, w, 1, ours, Some([70.0, 70.0]));
        p.fighting.target(ours)
    };
    let told = Told::Target(Some(target));
    p.fighting.tell(ours, told.clone());
    assert_eq!(recover(&mut p, &w), None);
    // Its last orders are a target all the same.
    assert_eq!(p.fighting.had(ours), Some(&Told::Target(None)));
    // The place it has is kept, and its target with it.
    p.fighting.tell(ours, told.clone());
    assert_eq!(recover(&mut p, &w), Some(target));
    // So it is with nowhere to go.
    unsupplied(&mut w);
    assert_eq!(recover(&mut p, &w), Some(target));
}

// computer-players#bombarder-targets
#[test]
fn a_bombarder_on_an_attack_is_given_the_nearest_enemy_with_strength_however_far() {
    let mut w = strips(&[1, 2, 2], &[(3, 5.0), (0, 5.0), (0, 45.0)]);
    let react = |w: &World, key: Key| reacts(&mut serving(&[0], key), w);
    assert_eq!(react(&w, Key::Attack(0)), []);
    let gun = data::Weapon {
        bombard: true,
        ..testing::rifle(50.0, 10.0)
    };
    let rifle = testing::rifle(12.0, 10.0);
    w.units[0].fighter.as_mut().unwrap().weapons = vec![rifle, gun];
    assert!(w.bombards_at_all(0));
    assert_eq!(react(&w, Key::Attack(0)), [testing::pursue(0, 1)]);
    // A building nearer it has no strength.
    w.add_buildings(&[testing::building(90, 2, [40.0, 5.0])]);
    assert_eq!(react(&w, Key::Attack(0)), [testing::pursue(0, 1)]);
    // With nothing else, it'll do.
    for u in [1, 2] {
        w.units[u].died = Some(0.0);
    }
    let orders = react(&w, Key::Attack(0));
    let house = Piece::Building(0);
    assert!(
        matches!(orders[..], [Command::Pursue { enemy, .. }] if enemy == house),
        "{orders:?}"
    );
    // In a fight it's given nothing.
    w.organizations[0].engaged = vec![house];
    assert_eq!(react(&w, Key::Attack(0)), []);
}

/// Has `template`'s things have `component`.
fn give_component(w: &mut World, template: &str, component: &str) {
    let names = [Id::from(component)].into();
    w.rules.components.insert(template.into(), names);
}

/// Player 1's bombarder on an attack goal, with player 2's airfield near it,
/// worth 50 itself, and an enemy regiment further off.
fn gun_by_an_airfield() -> World {
    let mut w = strips(&[1, 2, 2], &[(3, 5.0), (0, 5.0), (3, 50.0)]);
    let gun = data::Weapon {
        bombard: true,
        ..testing::rifle(50.0, 10.0)
    };
    w.units[0].fighter.as_mut().unwrap().weapons = vec![gun];
    w.add_buildings(&[testing::building_of("airfield", 90, 2, [40.0, 5.0])]);
    rate(&mut w, "airfield", 50.0);
    w.buildings[0].airbase.hangar = vec![crate::airfields::Berth {
        template: "soldier".into(),
        health: 1.0,
        out: None,
        outside: None,
    }];
    w
}

// computer-players#bombarder-stock-targets
#[test]
fn a_bombarder_goes_for_what_an_enemy_has_out_instead_of_what_houses_it() {
    let mut w = gun_by_an_airfield();
    let given = |w: &World| match reacts(&mut serving(&[0], Key::Attack(0)), w)[..] {
        [Command::Pursue { enemy, .. }] => enemy,
        ref orders => panic!("{orders:?}"),
    };
    let airfield = Piece::Building(0);
    assert_eq!(given(&w), airfield);
    give_component(&mut w, "airfield", "Denizen");
    assert_eq!(given(&w), Piece::Organization(1));
    // One standing in a regiment, as a Division HQ does, counts as that.
    let mut hq = w.clone();
    let regiment = testing::organization(91, "hq", 2, testing::member(92, [40.0, 5.0], 0.0));
    hq.buildings[0].organization = Some(Box::new(regiment));
    assert_eq!(given(&hq), airfield);
    // One that's out counts wherever it is, and with no strength.
    w.buildings[0].airbase.hangar[0].outside = Some(2);
    w.units[2].template = "unarmed".into();
    assert_eq!(given(&w), Piece::Organization(2));
    // One of its own side's, out when the airfield was taken, doesn't.
    let mut taken = w.clone();
    taken.organizations[2].owner = 1;
    assert_eq!(given(&taken), Piece::Organization(1));
    // It's kept to, and not ordered again.
    let mut p = serving(&[0], Key::Attack(0));
    assert_eq!(reacts(&mut p, &w).len(), 1);
    assert_eq!(reacts(&mut p, &w), []);
    // With nothing else, the airfield will do.
    for u in [1, 2] {
        w.units[u].died = Some(0.0);
    }
    assert_eq!(given(&w), airfield);
}

// computer-players#targets-ignore-fog
#[test]
fn a_building_that_cant_be_targeted_takes_no_unit() {
    let mut w = strips(&[1, 2], &[(0, 5.0), (3, 20.0)]);
    w.add_buildings(&[testing::building(90, 2, [8.0, 25.0])]);
    let react = |w: &World| reacts(&mut serving(&[0], Key::Attack(0)), w);
    assert_eq!(react(&w).len(), 1);
    let mut hidden = w.clone();
    hidden.buildings[0].fighter.targetable = false;
    assert_eq!(react(&hidden), []);
    // A city's centre is no exception.
    w.buildings[0].fighter.flags.push(Id::from("invulnerable"));
    assert_eq!(react(&w), []);
    w.buildings[0].zone = Some(10.0);
    assert_eq!(react(&w), []);
}

// computer-players#candidate-regiment-flags
#[test]
fn a_regiment_takes_its_turn_though_its_unit_is_invulnerable_but_a_lone_unit_doesnt() {
    let mut w = strips(&[1, 2, 2], &[(0, 5.0), (0, 20.0), (0, 40.0)]);
    // Nothing the rifles can be used on.
    w.units[2].fighter.as_mut().unwrap().flags = ["tank", "invulnerable"].map(Id::from).into();
    let react = |w: &World| reacts(&mut serving(&[0], Key::Attack(0)), w);
    // The last made goes first, and none can attack it.
    assert!(!w.lone(2));
    assert_eq!(react(&w), []);
    w.organizations[2].template = w.units[2].template.clone();
    assert!(w.lone(2));
    assert_eq!(react(&w), [testing::pursue(0, 1)]);
}

// computer-players#region-attack-target
#[test]
fn a_region_isnt_attacked_for_a_building_that_cant_be_unless_its_a_citys() {
    let house = testing::building(50, 2, [10.0, 30.0]);
    let mut w = testing::with_buildings(testing::skirmish(), &[house]);
    w.units[1].died = Some(0.0);
    rated_halves(&mut w);
    let onto = Command::MoveOnto {
        organization: 0,
        piece: Piece::Building(0),
    };
    let attacked = |w: &World| {
        let mut ego = mood();
        likes(&mut ego, "house", 500.0);
        ego.goal_engine.offensive_cv.min_cv_to_assign = 1.0;
        planner(vec![ego]).thought(w, 1).contains(&onto)
    };
    w.buildings[0].fighter.destructible = true;
    assert!(attacked(&w));
    let changes: [fn(&mut data::Fighter); 3] = [
        |f| f.targetable = false,
        |f| f.destructible = false,
        |f| f.flags.push(Id::from("invulnerable")),
    ];
    for change in changes {
        let mut w = w.clone();
        change(&mut w.buildings[0].fighter);
        assert!(!attacked(&w));
        give_component(&mut w, "house", "City");
        assert!(attacked(&w));
    }
}

// computer-players#city-candidates
#[test]
fn units_are_moved_onto_a_citys_buildings() {
    let mut w = strips(&[1, 1, 2], &[(0, 5.0), (0, 7.0), (3, 20.0)]);
    let mut centre = testing::building(90, 2, [8.0, 25.0]);
    centre.zone = Some(10.0);
    w.add_buildings(&[centre]);
    let orders = reacts(&mut serving(&[0, 1], Key::Attack(0)), &w);
    // Worth nothing in a fight, it takes one.
    let onto = Command::MoveOnto {
        organization: 1,
        piece: Piece::Building(0),
    };
    assert_eq!(orders, [onto]);
}

// computer-players#escort-targets
#[test]
fn a_construct_goals_escorts_are_given_targets_but_not_its_builder() {
    let w = strips(&[1, 1, 2], &[(0, 5.0), (0, 7.0), (0, 20.0)]);
    let key = Key::Construct(0);
    let mut p = serving(&[0, 1], key.clone());
    let sent = Work::Sent {
        workers: vec![1],
        region: 0,
        order: Command::Stop { organization: 1 },
        busy: Vec::new(),
        bonus: 0.0,
        strength: None,
    };
    p.work_on(key, sent);
    assert_eq!(reacts(&mut p, &w), [testing::pursue(0, 2)]);
}

// computer-players#escort-targets
#[test]
fn an_escort_left_over_outside_the_region_guards_its_centre() {
    let w = strips(&[1, 1], &[(1, 5.0), (0, 7.0)]);
    let key = Key::Unpack(0);
    let mut p = serving(&[0, 1], key.clone());
    let sent = Work::Sent {
        workers: vec![1],
        region: 0,
        order: Command::Stop { organization: 1 },
        busy: Vec::new(),
        bonus: 0.0,
        strength: None,
    };
    p.work_on(key, sent);
    let centre = Command::Guard {
        organization: 0,
        to: w.regions.regions[0].centre,
        facing: None,
    };
    assert_eq!(reacts(&mut p, &w), [centre]);
}

/// A mood whose regiments line up unless an attack goal's are in combat,
/// when they go wide, and on no goal go wide unless threatened.
fn formations_mood() -> Ego {
    use data::sai::Formations;
    let mut ego = mood();
    let reacting = &mut ego.reactive_ai;
    reacting.default_formation = Formations {
        unthreatened_formation: Some(Id::from("wide")),
        threatened_formation: Some(Id::from("line")),
        combat_formation: Some(Id::from("line")),
        ..Default::default()
    };
    reacting.goal_formation.push(Formations {
        goal_ids: Some(Id::from("ATTACK_REGION")),
        unthreatened_formation: Some(Id::from("line")),
        threatened_formation: Some(Id::from("line")),
        combat_formation: Some(Id::from("WIDE")),
    });
    ego
}

/// The formation orders among `orders`.
fn formation_orders(orders: Vec<Command>) -> Vec<Command> {
    (orders.into_iter())
        .filter(|o| matches!(o, Command::Formation { .. }))
        .collect()
}

#[test]
fn reacting_puts_a_regiment_in_its_goals_combat_formation_near_an_enemy_it_sees() {
    let mut w = testing::skirmish();
    halves(&mut w);
    rate(&mut w, "soldier", 50.0);
    let mut p = planner(vec![formations_mood()]);
    let orders = formation_orders(super::fighting::react(&mut p, &w, 1));
    assert_eq!(orders, [], "on no goal it keeps to its line");
    p.serve(Member::Organization(0), Key::Attack(0));
    let wide = Command::Formation {
        organization: 0,
        formation: 1,
    };
    let orders = formation_orders(super::fighting::react(&mut p, &w, 1));
    assert_eq!(orders, std::slice::from_ref(&wide));
    w.apply(1, wide).unwrap();
    let orders = formation_orders(super::fighting::react(&mut p, &w, 1));
    assert_eq!(orders, [], "it's in it already");
}

#[test]
fn reacting_puts_a_regiment_in_formation_by_its_regions_strength() {
    let (w, _) = unseen_enemy();
    let wide = Command::Formation {
        organization: 0,
        formation: 1,
    };
    let react = |ratio: f32, pictured: bool| {
        let mut ego = formations_mood();
        ego.reactive_ai.threatened_region_influence_ratio = ratio;
        let mut p = planner(vec![ego]);
        if pictured {
            p.refresh_strength(&w, 1);
        }
        formation_orders(super::fighting::react(&mut p, &w, 1))
    };
    assert_eq!(react(f32::MAX, true), [wide], "unthreatened");
    assert_eq!(react(0.0, true), [], "threatened");
    assert_eq!(
        react(f32::MAX, false),
        [],
        "threatened with no strength of its own"
    );
}

#[test]
fn reacting_counts_an_enemy_next_door_it_knows_of_as_combat() {
    let mut w = testing::skirmish();
    halves(&mut w);
    let side = w.pathing.size();
    testing::shift(&mut w, 1, [side * 3.0 / 4.0, 30.0]);
    rate(&mut w, "soldier", 50.0);
    assert_ne!(w.regions.at(w.centre(0)), w.regions.at(w.centre(1)));
    let react = |w: &World| {
        let mut p = planner(vec![formations_mood()]);
        p.serve(Member::Organization(0), Key::Attack(0));
        formation_orders(super::fighting::react(&mut p, w, 1))
    };
    let wide = Command::Formation {
        organization: 0,
        formation: 1,
    };
    assert_eq!(react(&w), [wide], "seen in the next region");
    let sight = data::Sight {
        range: 5.0,
        remote: 0.0,
    };
    w.rules.sights.insert(Id::from("squad"), sight);
    w.set_fog(data::FogSetting::Explored);
    w.tick();
    assert!(!w.sees_units(1)[1]);
    assert_eq!(react(&w), [], "neither seen nor remembered");
    // Nor does one its last plan saw count, having gone out of sight since.
    let mut p = planner(vec![formations_mood()]);
    p.serve(Member::Organization(0), Key::Attack(0));
    p.know(super::picture::Known {
        piece: Piece::Organization(1),
        at: w.centre(1),
        seen: true,
    });
    let orders = super::fighting::react(&mut p, &w, 1);
    assert_eq!(formation_orders(orders), [], "out of sight since");
}

/// A map of four regions in a row, `M1`, `M2` on the main land mass, a
/// strip of water `W`, and an islet `I`, with a company that's flown in.
fn shores() -> World {
    let mut w = testing::open_ground();
    for x in 26..30 {
        for y in 0..40 {
            w.pathing.set(map::Tile::new(x, y), map::Domain::Naval);
        }
    }
    let at = |x: f32, next: &[usize]| Region {
        centre: [x, 40.0],
        neighbours: next.iter().map(|&n| (n, 20.0)).collect(),
        island: None,
    };
    let regions = vec![
        at(12.0, &[1]),
        at(36.0, &[0, 2]),
        at(56.0, &[1, 3]),
        at(70.0, &[2]),
    ];
    w.regions = Arc::new(Regions::laid_out(&w.pathing, regions));
    let company = testing::raised_company(&mut w, 1);
    testing::recruits(&mut w, "house", company, 1.0);
    w.rules
        .airlifts
        .insert(Id::from("company"), testing::airlift());
    w
}

/// A mood whose drops and landings go by their numbers alone.
fn dropping() -> Ego {
    let mut ego = mood();
    let r = &mut ego.goal_engine.recruiting;
    r.recruit_by_air_fuzziness = 0.0;
    r.recruit_by_air_target_search_fuzziness = 0.0;
    ego
}

/// Where `p` drops a company recruited at `from`, with `fights` those it
/// weighed last think, with
/// player 1's and its enemies' influence in each region set to `ours` and
/// `theirs`.
fn dropped(
    p: &mut Planner,
    w: &World,
    fights: &[super::planner::Goal],
    from: [f32; 2],
    ours: [f32; 4],
    theirs: [f32; 4],
) -> Option<usize> {
    let mut memory = Vec::new();
    let mut picture = super::picture::Picture::new(w, 1, &mut memory);
    picture.friendly = ours.to_vec();
    picture.enemy = theirs.to_vec();
    picture.friendly_static = vec![0.0; 4];
    picture.enemy_static = vec![0.0; 4];
    p.delivering.remember(fights);
    let template = Id::from("company");
    let to = super::delivering::drop_at(p, &picture, &template, from)?;
    assert!(w.room_to_land(1, &template, to), "no room at {to:?}");
    w.regions.at(to)
}

/// A company of player 1's at `at`, engaged with one of player 2's
/// beside it.
fn engaged_at(w: &mut World, at: [f32; 2]) -> usize {
    let mut company = testing::raised_company(w, 1);
    company.place(at, [0.0, 1.0]);
    let ours = w.add_organization(&company);
    // The enemy it fights beside it, as a regiment that can move is
    // worth nothing to defend.
    let mut enemy = testing::raised_company(w, 2);
    enemy.place(at, [0.0, -1.0]);
    let enemy = w.add_organization(&enemy);
    w.organizations[ours].engaged = vec![crate::Piece::Organization(enemy)];
    ours
}

#[test]
fn the_main_land_mass_and_the_islet_are_told_apart() {
    let w = shores();
    assert_eq!(w.regions.main_island(), [0, 1]);
    assert_eq!(w.regions.regions[3].island, Some(1));
}

#[test]
fn a_drop_reinforces_the_fight_where_its_units_are_engaged() {
    let mut w = shores();
    let ours = engaged_at(&mut w, [36.0, 40.0]);
    let mut ego = dropping();
    ego.goal_engine
        .recruiting
        .recruit_by_air_target_search_depth = 0;
    let fights = [fight(1, false, 100.0, &w), fight(0, false, 500.0, &w)];
    let mut p = planner(vec![ego]);
    let even = [1.0; 4];
    // Region 0's fight is worth more, but none of its units fights there.
    assert_eq!(
        dropped(&mut p, &w, &fights, [20.0, 20.0], even, even),
        Some(1)
    );
    // Being attacked without fighting back is fighting too.
    let engaged = std::mem::take(&mut w.organizations[ours].engaged);
    let crate::Piece::Organization(enemy) = engaged[0] else {
        panic!("{engaged:?}");
    };
    w.organizations[enemy].engaged = vec![crate::Piece::Organization(ours)];
    assert_eq!(
        dropped(&mut p, &w, &fights, [20.0, 20.0], even, even),
        Some(1)
    );
    // With neither, there's no fight to reinforce, and the recruiter is
    // on the main land mass, so nothing's dropped.
    w.organizations[enemy].engaged.clear();
    assert_eq!(dropped(&mut p, &w, &fights, [20.0, 20.0], even, even), None);
}

#[test]
fn a_drop_goes_to_the_fight_nearest_even() {
    let mut w = shores();
    for at in [[12.0, 40.0], [36.0, 40.0]] {
        engaged_at(&mut w, at);
    }
    let mut ego = dropping();
    ego.goal_engine
        .recruiting
        .recruit_by_air_target_search_depth = 0;
    let fights = [fight(0, false, 100.0, &w), fight(1, true, 100.0, &w)];
    let mut p = planner(vec![ego]);
    // Losing badly at 0 (0.25 squared) is worth less than winning at 1
    // (1 / 2).
    let (ours, theirs) = ([1.0, 2.0, 0.0, 0.0], [4.0, 1.0, 0.0, 0.0]);
    assert_eq!(
        dropped(&mut p, &w, &fights, [20.0, 20.0], ours, theirs),
        Some(1)
    );
    // With nothing of its own at 0 it counts as the least ratio, and with
    // no enemy at 1 the most.
    let (ours, theirs) = ([0.0, 2.0, 0.0, 0.0], [4.0, 0.0, 0.0, 0.0]);
    let fights = [fight(0, false, 1000.0, &w), fight(1, true, 100.0, &w)];
    // 1000 × 0.2² = 40 against 100 × 1/5 = 20.
    assert_eq!(
        dropped(&mut p, &w, &fights, [20.0, 20.0], ours, theirs),
        Some(0)
    );
}

#[test]
fn an_attack_being_carried_out_is_reinforced_by_its_strength_against_what_it_wants() {
    let w = shores();
    let fights = [fight(1, true, 100.0, &w)];
    let mut ego = dropping();
    ego.goal_engine
        .recruiting
        .recruit_by_air_target_search_depth = 0;
    let mut p = planner(vec![ego]);
    let even = [1.0; 4];
    // Not carried out at the last think, it's no fight to reinforce.
    assert_eq!(dropped(&mut p, &w, &fights, [20.0, 20.0], even, even), None);
    p.carry(Key::Attack(1));
    assert_eq!(
        dropped(&mut p, &w, &fights, [20.0, 20.0], even, even),
        Some(1)
    );
}

#[test]
fn a_drop_lands_in_the_safest_region_near_the_fight() {
    let mut w = shores();
    engaged_at(&mut w, [36.0, 40.0]);
    let fights = [fight(1, false, 100.0, &w)];
    let mut p = planner(vec![dropping()]);
    // Region 0, a step from the fight, is held by its side.
    let (ours, theirs) = ([5.0, 1.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0]);
    assert_eq!(
        dropped(&mut p, &w, &fights, [20.0, 20.0], ours, theirs),
        Some(0)
    );
    // Nor in water or on the islet, however safe, off the fight's land.
    let (ours, theirs) = ([2.0, 1.0, 9.0, 9.0], [1.0, 1.0, 0.0, 0.0]);
    assert_eq!(
        dropped(&mut p, &w, &fights, [20.0, 20.0], ours, theirs),
        Some(0)
    );
}

#[test]
fn with_no_fight_to_reinforce_a_drop_from_off_the_main_land_lands_as_a_boat_would() {
    let w = shores();
    let mut p = planner(vec![dropping()]);
    let none = [0.0; 4];
    // Nearest the islet.
    assert_eq!(dropped(&mut p, &w, &[], [70.0, 40.0], none, none), Some(1));
    // Away from the enemy, held between the floor and the ceiling: 34 +
    // 100 against 58.
    let theirs = [0.0, 500.0, 0.0, 0.0];
    assert_eq!(
        dropped(&mut p, &w, &[], [70.0, 40.0], none, theirs),
        Some(0)
    );
    // Where it's strongest the floor holds: 34 − 50 against 58 − 50.
    let ours = [1000.0, 1000.0, 0.0, 0.0];
    assert_eq!(dropped(&mut p, &w, &[], [70.0, 40.0], ours, none), Some(1));
}

#[test]
fn a_landing_prefers_a_region_where_its_side_has_a_building() {
    let mut w = shores();
    let house = testing::building(9, 1, [12.0, 30.0]);
    w.add_buildings(&[house]);
    let mut p = planner(vec![dropping()]);
    let none = [0.0; 4];
    // 58 − 150 against 34.
    assert_eq!(dropped(&mut p, &w, &[], [70.0, 40.0], none, none), Some(0));
}

#[test]
fn it_has_what_it_recruits_by_air_dropped_where_its_units_fight() {
    let mut w = shores();
    let hq = testing::building(5, 1, [20.0, 20.0]);
    w.pathing.block(hq.obstacle.as_ref().unwrap());
    w.add_buildings(&[hq]);
    w.set_stockpile(1, 500.0);
    rate(&mut w, "soldier", 50.0);
    engaged_at(&mut w, [36.0, 40.0]);
    let mut ego = dropping();
    ego.goal_engine
        .recruiting
        .recruit_by_air_target_search_depth = 0;
    let mut p = planner(vec![ego]);
    // Its first think has no fights of a think before to go by.
    let first = p.thought(&w, 1);
    assert!(
        !first.iter().any(|o| matches!(o, Command::Deliver { .. })),
        "{first:?}"
    );
    w.time += 30.0;
    let orders = p.thought(&w, 1);
    let to = orders.iter().find_map(|o| match o {
        Command::Deliver { template, to, .. } if template.as_str() == "company" => Some(*to),
        _ => None,
    });
    let to = to.unwrap_or_else(|| panic!("nothing dropped: {orders:?}"));
    assert_eq!(w.regions.at(to), Some(1));
    // Nothing commissions it to come out of the HQ.
    assert!(!orders.contains(&testing::commission(0, "company")));
}

#[test]
fn with_no_clear_spot_a_drop_goes_to_the_regions_centre() {
    // `computer-players#delivered-recruit-spot`
    let mut w = shores();
    engaged_at(&mut w, [36.0, 40.0]);
    // Blocked all round the centre, out to the furthest ring.
    let block = map::Obstacle::new(
        [36.0, 40.0],
        [0.0, 1.0],
        data::Shape::Circle { radius: 30.0 },
    );
    w.scenery.push(block);
    let mut ego = dropping();
    ego.goal_engine
        .recruiting
        .recruit_by_air_target_search_depth = 0;
    let mut p = planner(vec![ego]);
    p.delivering.remember(&[fight(1, false, 100.0, &w)]);
    let mut memory = Vec::new();
    let mut picture = super::picture::Picture::new(&w, 1, &mut memory);
    (picture.friendly, picture.enemy) = (vec![1.0; 4], vec![1.0; 4]);
    let template = Id::from("company");
    let to = super::delivering::drop_at(&mut p, &picture, &template, [20.0, 20.0]);
    assert_eq!(to, Some([36.0, 40.0]));
    assert!(!w.room_to_land(1, &template, [36.0, 40.0]));
}

#[test]
fn it_saves_for_a_drop_whatever_room_there_is_to_land() {
    // `computer-players#delivered-recruit-spot`
    let mut w = shores();
    let hq = testing::building(5, 1, [20.0, 20.0]);
    w.pathing.block(hq.obstacle.as_ref().unwrap());
    w.add_buildings(&[hq]);
    w.rules.economy = data::EconomyRules {
        resources: testing::aa_resources(),
        stockpile_max: 99999.0,
        ..Default::default()
    };
    w.set_stockpile(1, 100.0);
    earns(&mut w);
    let company = w.rules.economies.entry(Id::from("company")).or_default();
    company.cost = testing::amounts(&[("money", 250.0)]);
    let saved_for = |to| {
        let command = Command::Deliver {
            building: 0,
            template: Id::from("company"),
            to,
        };
        assert_eq!(w.check(1, &command), Err(crate::Refused::Unaffordable));
        let key = Key::Recruit(Id::from("company"), 1);
        let mut goals = vec![Goal {
            key: key.clone(),
            priority: 500.0,
            cost: 250.0,
            work: Work::Order(command),
        }];
        let mut p = planner(vec![saves()]);
        p.weigh(&w, &mut goals);
        chooses(&mut p, &w, goals);
        p.carried_out(&key)
    };
    assert!(saved_for([30.0, 40.0]));
    // Onto the HQ.
    assert!(saved_for([20.0, 20.0]));
}

#[test]
fn a_truck_landed_by_boat_where_the_enemy_is_stronger_is_hardly_wanted() {
    let mut w = base();
    w.rules
        .transports
        .insert(Id::from("truck"), Id::from("boat"));
    let mut ego = mood();
    asks_for(&mut ego, "oil", 250.0);
    ego.goal_engine.goal_priority.push(GoalPriority {
        goal_ids: Some(Id::from("RECRUIT")),
        minimum: 1.0,
        ..Default::default()
    });
    assert_eq!(
        planner(vec![ego.clone()]).thought(&w, 1),
        [testing::commission(0, "truck")]
    );
    // An enemy company lands in the way of where it would come ashore.
    let mut enemy = testing::raised_company(&mut w, 2);
    enemy.place([20.0, 40.0], [0.0, 1.0]);
    w.add_organization(&enemy);
    rate(&mut w, "soldier", 50.0);
    let orders = planner(vec![ego]).thought(&w, 1);
    assert!(
        !orders.contains(&testing::commission(0, "truck")),
        "{orders:?}"
    );
}

#[test]
fn a_landing_from_the_water_is_on_the_shore_of_its_sea() {
    let mut w = shores();
    let house = testing::building(9, 1, [12.0, 30.0]);
    w.add_buildings(&[house]);
    let mut p = planner(vec![dropping()]);
    let none = [0.0; 4];
    // Region 0 has the building, but only region 1 borders the water.
    assert_eq!(dropped(&mut p, &w, &[], [56.0, 40.0], none, none), Some(1));
}

#[test]
fn a_carried_attack_is_weighed_by_the_strength_its_units_bring() {
    use super::planner::Work;
    let mut w = shores();
    rate(&mut w, "soldier", 50.0);
    let mut company = testing::raised_company(&mut w, 1);
    company.place([36.0, 40.0], [0.0, 1.0]);
    let ours = w.add_organization(&company);
    let value = super::picture::combat_value(&w, crate::Piece::Organization(ours));
    assert!(value > 0.0);
    // Each attack wants just what the company brings.
    let mut fights = [fight(0, true, 100.0, &w), fight(1, true, 100.0, &w)];
    for f in &mut fights {
        if let Work::Force { strength, .. } = &mut f.work {
            strength.target = value;
        }
    }
    let mut ego = dropping();
    ego.goal_engine
        .recruiting
        .recruit_by_air_target_search_depth = 0;
    ego.goal_engine.combat.linked_region_distance = 0;
    let mut p = planner(vec![ego]);
    p.carry(Key::Attack(0));
    p.carry(Key::Attack(1));
    let even = [1.0; 4];
    // With nothing on either, both are at the least ratio, and the first
    // wins.
    assert_eq!(
        dropped(&mut p, &w, &fights, [20.0, 20.0], even, even),
        Some(0)
    );
    // The company on the attack on 1 brings it even, which wants help most.
    p.serve(Member::Organization(ours), Key::Attack(1));
    assert_eq!(
        dropped(&mut p, &w, &fights, [20.0, 20.0], even, even),
        Some(1)
    );
}

#[test]
fn its_centre_is_the_middle_of_the_buildings_it_has_held_long_enough() {
    let houses = [
        testing::building(50, 1, [20.0, 20.0]),
        testing::building(51, 1, [40.0, 60.0]),
    ];
    let mut w = testing::with_buildings(testing::economy(), &houses);
    let mut p = planner(vec![mood()]);
    p.keeping.watch(&w, 1);
    let centre = |p: &Planner, w: &World| {
        let picture = super::picture::Picture::new(w, 1, &mut Vec::new());
        super::fighting::side_centre(p, &picture)
    };
    assert_eq!(centre(&p, &w), None);
    let long_enough = mood().goal_engine.exploration.kingdom_center_min_time_owned;
    w.time = long_enough;
    let picture = super::picture::Picture::new(&w, 1, &mut Vec::new());
    let held: Vec<[f32; 2]> = (picture.buildings.iter())
        .map(|&b| w.buildings[b].position)
        .collect();
    assert!(held.len() >= 2);
    let n = held.len() as f32;
    let mean = |i: usize| held.iter().map(|p| p[i]).sum::<f32>() / n;
    let [x, y] = centre(&p, &w).unwrap();
    assert!((x - mean(0)).abs() < 1e-4 && (y - mean(1)).abs() < 1e-4);
}

#[test]
fn worth_falls_away_from_its_centre_across_the_map() {
    let w = testing::economy();
    let ego = mood();
    let v = &ego.goal_engine.actor_value;
    let size = w.pathing.size();
    let factor = |centre, at| super::liking::distance_factor(&ego, &w, centre, at);
    assert_eq!(factor(None, [10.0, 10.0]), 1.0);
    assert_eq!(
        factor(Some([10.0, 10.0]), [10.0, 10.0]),
        v.distance_mult_max
    );
    let far = factor(Some([0.0, 0.0]), [size, size]);
    assert!((far - v.distance_mult_min).abs() < 1e-5, "{far}");
    let near = factor(Some([0.0, 0.0]), [size / 4.0, size / 4.0]);
    assert!(far < near && near < v.distance_mult_max, "{near}");
    // Off the map it's whole.
    assert_eq!(factor(Some([0.0, 0.0]), [size + 1.0, 0.0]), 1.0);
}

#[test]
fn a_target_is_worth_less_the_farther_it_is_from_its_centre() {
    let houses = [testing::building(50, 2, [30.0, 30.0])];
    let w = testing::with_buildings(testing::economy(), &houses);
    let piece = crate::Piece::Building(w.buildings.len() - 1);
    let mut ego = mood();
    likes(&mut ego, "house", 100.0);
    let mut picture = super::picture::Picture::new(&w, 1, &mut Vec::new());
    let at = w.buildings[w.buildings.len() - 1].position;
    let worth = |picture: &super::picture::Picture, parts| {
        super::fighting::piece_worth(&ego, picture, piece, parts)
    };
    let (target, operation) = (
        super::liking::Parts::TARGET,
        super::liking::Parts::OPERATION,
    );
    let whole = worth(&picture, target);
    assert_eq!(whole, worth(&picture, operation));
    picture.side_centre = Some(at);
    assert_eq!(worth(&picture, target), whole);
    let size = w.pathing.size();
    picture.side_centre = Some([size, size]);
    let far = worth(&picture, target);
    // Nor is a special operation's aim, nor what the mood likes it by.
    assert_eq!(worth(&picture, operation), whole);
    let liked = super::liking::priority(&ego, &picture, w.template_of(piece.into()), true);
    let d = super::liking::distance_factor(&ego, &w, picture.side_centre, at);
    assert!(d < 1.0);
    assert!(
        ((far - liked) - (whole - liked) * d).abs() < 1e-3,
        "{far} {whole}"
    );
}

/// [`hurt`] at a fifth of its health and at war, its regiment on an
/// attack goal fighting a company of player 2's, and a planner with
/// `ego`.
fn losing_fight(ego: Ego) -> (World, Planner, usize) {
    let mut w = hurt(0.2);
    w.sides = testing::at_war();
    let ours = 1;
    let mut enemy = testing::raised_company(&mut w, 2);
    enemy.place([70.0, 72.0], [0.0, -1.0]);
    let enemy = w.add_organization(&enemy);
    w.organizations[ours].engaged = vec![crate::Piece::Organization(enemy)];
    w.organizations[enemy].engaged = vec![crate::Piece::Organization(ours)];
    let mut p = planner(vec![ego]);
    p.serve(Member::Organization(ours), Key::Attack(0));
    (w, p, ours)
}

#[test]
fn a_hurt_regiment_losing_its_fight_recovers_with_no_goal_to_leave() {
    let (w, mut p, ours) = losing_fight(mood());
    p.release(Member::Organization(ours));
    let orders = super::fighting::react(&mut p, &w, 1);
    assert!(runs(&orders, ours), "{orders:?}");
    assert!(p.fighting.retreating(ours));
    assert_eq!(p.serving_of(ours), Some(&Key::Recover(ours)));
}

#[test]
fn a_ship_losing_its_fight_carries_on_with_its_goal() {
    let (mut w, mut p, ours) = losing_fight(mood());
    for u in w.organizations[ours].units.clone() {
        w.units[u].domain = map::Domain::Naval;
    }
    let orders = super::fighting::react(&mut p, &w, 1);
    assert!(!runs(&orders, ours), "{orders:?}");
    assert!(!p.fighting.retreating(ours));
    assert_eq!(p.serving_of(ours), Some(&Key::Attack(0)));
}

#[test]
fn a_hurt_regiment_retreats_only_from_what_attacks_or_shells_it() {
    let (mut w, mut p, ours) = losing_fight(mood());
    let Some(&enemy) = w.organizations[ours].engaged.first() else {
        unreachable!()
    };
    let crate::Piece::Organization(e) = enemy else {
        unreachable!()
    };
    w.organizations[e].engaged.clear();
    super::fighting::react(&mut p, &w, 1);
    assert!(!p.fighting.retreating(ours), "it's the only one attacking");
    w.organizations[ours].engaged.clear();
    w.organizations[ours].bombarded.push(crate::Bombarder {
        by: enemy,
        time: w.time,
        length: 1.0,
    });
    super::fighting::react(&mut p, &w, 1);
    assert!(p.fighting.retreating(ours), "it's shelled");
}

// computer-players#recover-priority
#[test]
fn members_missing_count_against_a_regiments_average_health() {
    let mut w = hurt(1.0);
    let units = w.organizations[1].units.clone();
    assert!(units.len() > 1);
    let average = |w: &World| super::picture::average_health(w, 1);
    assert_eq!(average(&w), 1.0);
    w.units[units[1]].died = Some(w.time);
    let left = (units.len() - 1) as f32 / units.len() as f32;
    assert!((average(&w) - left).abs() < 1e-5);
}

/// Adds a whole regiment of `player`'s that uses supply to `w`.
fn arrive(w: &mut World, player: u32) -> usize {
    let mut company = testing::raised_company(w, player);
    company.place([60.0, 60.0], [0.0, 1.0]);
    let r = w.add_organization(&company);
    assert!(w.uses_supply(r) && !w.lone(r));
    r
}

// computer-players#arrives-hurt
#[test]
fn a_new_regiment_waits_on_its_recover_goal_with_no_orders_until_a_plan() {
    let mut w = hurt(1.0);
    let mut p = planner(vec![mood()]);
    super::fighting::watch(&mut p, &w, 1);
    assert_eq!(p.serving_of(1), None, "there from the start and whole");
    let new = arrive(&mut w, 1);
    super::fighting::watch(&mut p, &w, 1);
    assert_eq!(p.serving_of(new), Some(&Key::Recover(new)));
    assert!(p.fighting.retreating(new));
    let orders = super::fighting::react(&mut p, &w, 1);
    assert!(!runs(&orders, new), "{orders:?}");
    assert_eq!(p.serving_of(new), Some(&Key::Recover(new)));
    // Looked at the once.
    p.release(Member::Organization(new));
    super::fighting::watch(&mut p, &w, 1);
    assert_eq!(p.serving_of(new), None);
}

#[test]
fn a_plan_lets_go_of_a_new_regiment_waiting_to_recover() {
    let mut w = hurt(1.0);
    let mut p = planner(vec![mood()]);
    super::fighting::watch(&mut p, &w, 1);
    let new = arrive(&mut w, 1);
    p.thought(&w, 1);
    assert_ne!(p.serving_of(new), Some(&Key::Recover(new)));
    assert!(!p.fighting.retreating(new));
}

#[test]
fn a_regiment_changing_sides_or_there_at_the_start_is_judged_by_its_health() {
    let goes = |health: f32, start: bool| {
        let mut w = hurt(health);
        let mut p = planner(vec![mood()]);
        if !start {
            w.organizations[1].owner = 2;
            super::fighting::watch(&mut p, &w, 1);
            w.organizations[1].owner = 1;
        }
        super::fighting::watch(&mut p, &w, 1);
        p.serving_of(1) == Some(&Key::Recover(1))
    };
    for start in [true, false] {
        assert!(goes(0.2, start) && !goes(1.0, start), "{start}");
    }
}

// computer-players#who-recovers
#[test]
fn units_there_when_a_side_is_taken_over_never_recover_but_later_ones_do() {
    let (mut w, p, ours) = losing_fight(mood());
    let mut p = p.taking_over();
    super::fighting::watch(&mut p, &w, 1);
    super::fighting::react(&mut p, &w, 1);
    assert_eq!(p.serving_of(ours), Some(&Key::Attack(0)));
    let new = arrive(&mut w, 1);
    super::fighting::watch(&mut p, &w, 1);
    assert_eq!(p.serving_of(new), Some(&Key::Recover(new)));
}

/// Takes away every supply its side could go to.
fn unsupplied(w: &mut World) {
    for b in &mut w.buildings {
        b.supply.zone = None;
    }
}

#[test]
fn a_hurt_regiment_losing_its_fight_goes_over_to_its_recover_goal() {
    let (w, mut p, ours) = losing_fight(mood());
    let orders = super::fighting::react(&mut p, &w, 1);
    assert!(runs(&orders, ours), "{orders:?}");
    assert!(p.fighting.retreating(ours));
    assert_eq!(p.serving_of(ours), Some(&Key::Recover(ours)));
}

#[test]
fn a_regiment_that_cant_recover_doesnt_retreat_unless_its_morale_is_critical() {
    let (mut w, mut p, ours) = losing_fight(mood());
    unsupplied(&mut w);
    super::fighting::react(&mut p, &w, 1);
    assert!(!p.fighting.retreating(ours));
    let o = &mut w.organizations[ours];
    (o.morale, o.morale_max) = (10.0, 100.0);
    super::fighting::react(&mut p, &w, 1);
    assert!(p.fighting.retreating(ours));
}

#[test]
fn retreating_weighs_the_fight_out_to_its_depth() {
    // An ally of the same side fighting the same enemy at full health.
    let add_ally = |w: &mut World, ours: usize| {
        let enemy = w.organizations[ours].engaged[0];
        let mut company = testing::raised_company(w, 1);
        company.place([72.0, 70.0], [0.0, 1.0]);
        let ally = w.add_organization(&company);
        w.organizations[ally].engaged = vec![enemy];
    };
    let (mut w, mut p, ours) = losing_fight(mood());
    add_ally(&mut w, ours);
    super::fighting::react(&mut p, &w, 1);
    assert!(
        p.fighting.retreating(ours),
        "one step out sees only its enemy"
    );
    let mut ego = mood();
    ego.reactive_ai.unit_retreat_depth = 2;
    let (mut w, mut p, ours) = losing_fight(ego);
    add_ally(&mut w, ours);
    super::fighting::react(&mut p, &w, 1);
    assert!(!p.fighting.retreating(ours), "two steps out sees its ally");
    let mut ego = mood();
    ego.reactive_ai.unit_retreat_depth = 0;
    let (w, mut p, ours) = losing_fight(ego);
    super::fighting::react(&mut p, &w, 1);
    assert!(!p.fighting.retreating(ours), "none out sees no enemy");
}

/// Sets each member of the organization at `r` to `share` of its health.
fn heal(w: &mut World, r: usize, share: f32) {
    for u in w.organizations[r].units.clone() {
        w.units[u].health = share * w.max_health(u);
    }
}

#[test]
fn a_recovering_regiment_stays_on_its_recover_goal_while_its_supply_stands() {
    let (mut w, mut p, ours) = losing_fight(mood());
    super::fighting::react(&mut p, &w, 1);
    heal(&mut w, ours, 1.0);
    super::fighting::react(&mut p, &w, 1);
    assert_eq!(p.serving_of(ours), Some(&Key::Recover(ours)));
    assert!(p.fighting.retreating(ours));
}

#[test]
fn a_recovering_regiment_rejoins_its_regions_defence_once_its_supply_packs_up() {
    for (health, why) in [(0.31, "healed"), (0.2, "unable to recover")] {
        let (mut w, mut p, ours) = losing_fight(mood());
        super::fighting::react(&mut p, &w, 1);
        heal(&mut w, ours, health);
        unsupplied(&mut w);
        let orders = super::fighting::react(&mut p, &w, 1);
        let region = w.regions.at(w.centre(ours)).unwrap();
        assert_eq!(p.serving_of(ours), Some(&Key::Defend(region)), "{why}");
        assert!(p.carried_out(&Key::Defend(region)), "{why}");
        // It goes on with its recover orders, no longer marked.
        assert!(!p.fighting.retreating(ours), "{why}");
        let ordered = orders.iter().any(|c| c.organization() == Some(ours));
        assert!(!ordered, "{why}: {orders:?}");
    }
}

#[test]
fn a_recovering_regiment_still_hurt_with_its_supply_packed_up_recovers_again() {
    let (mut w, mut p, ours) = losing_fight(mood());
    super::fighting::react(&mut p, &w, 1);
    unsupplied(&mut w);
    // Its morale is critical, so it can still recover.
    let o = &mut w.organizations[ours];
    (o.morale, o.morale_max) = (10.0, 100.0);
    super::fighting::react(&mut p, &w, 1);
    assert_eq!(p.serving_of(ours), Some(&Key::Recover(ours)));
}

/// Gives a member of the organization at `r` a new id, as a replacement
/// joining it has.
fn replaced(w: &mut World, r: usize) {
    let u = w.organizations[r].units[0];
    w.units[u].id += 1000;
}

#[test]
fn a_marked_regiment_made_up_to_strength_is_unmarked_and_given_its_goals_orders() {
    let w = fogged_allies();
    let mut p = planner(vec![exploring_mood()]);
    assert!(explores(&p.thought(&w, 1)));
    let to = w.regions.regions[1].centre;
    p.fighting.mark(&w, 0);
    // With no new member, it stays marked.
    let orders = super::fighting::react(&mut p, &w, 1);
    assert!(p.fighting.retreating(0) && !explores(&orders), "{orders:?}");
    // It's sent even from where it's already headed for the region.
    let mut w = w;
    let explore = Command::Explore {
        organization: 0,
        to,
    };
    w.apply(1, explore.clone()).unwrap();
    replaced(&mut w, 0);
    let orders = super::fighting::react(&mut p, &w, 1);
    assert!(!p.fighting.retreating(0));
    assert!(orders.contains(&explore), "{orders:?}");
}

// computer-players#thing-control-off
#[test]
fn a_marked_regiment_switched_off_then_made_up_gets_no_orders() {
    let mut w = fogged_allies();
    let mut p = planner(vec![exploring_mood()]);
    let mut turns = Turns::default();
    p.think(&w, 1, &mut turns);
    assert!(p.serving_of(0).is_some());
    p.fighting.mark(&w, 0);
    let id = w.organizations[0].id;
    w.triggers.computer.off_for_things.insert(id);
    replaced(&mut w, 0);
    // Its next reaction, before its next plan.
    w.time += p.ego().reactive_ai.think_frequency.max(0.1);
    let batches = p.think(&w, 1, &mut turns);
    assert_eq!(batches.len(), 1);
    let ordered = (batches.iter().flat_map(|b| &b.orders)).any(|c| c.organization() == Some(0));
    assert!(!ordered, "{batches:?}");
    assert!(!p.fighting.retreating(0));
}

// computer-players#thing-control-off
#[test]
fn a_thing_switched_off_and_on_between_thinks_is_free() {
    let mut w = fogged_allies();
    let mut p = planner(vec![exploring_mood()]);
    let mut turns = Turns::default();
    p.think(&w, 1, &mut turns);
    let goal = p.serving_of(0).cloned();
    assert!(goal.is_some());
    p.fighting.mark(&w, 0);
    // Its whole side switched off, it forgets nothing.
    w.triggers.computer.off_for_sides.insert(1);
    p.think(&w, 1, &mut turns);
    assert_eq!(p.serving_of(0).cloned(), goal);
    assert!(p.fighting.retreating(0));
    w.triggers.computer.off_for_sides.clear();
    let id = w.organizations[0].id;
    w.triggers.computer.off_for_things.insert(id);
    p.think(&w, 1, &mut turns);
    w.triggers.computer.off_for_things.clear();
    p.think(&w, 1, &mut turns);
    assert_eq!(p.serving_of(0), None);
    assert!(!p.fighting.retreating(0));
}

#[test]
fn a_marked_regiment_made_up_on_an_attack_goal_is_only_unmarked() {
    let (mut w, mut p, ours) = losing_fight(mood());
    w.organizations[ours].engaged.clear();
    heal(&mut w, ours, 1.0);
    p.fighting.mark(&w, ours);
    // It's sent back to a supply provider, which stands.
    super::fighting::react(&mut p, &w, 1);
    replaced(&mut w, ours);
    let orders = super::fighting::react(&mut p, &w, 1);
    assert!(!p.fighting.retreating(ours));
    let ordered = orders.iter().any(|c| c.organization() == Some(ours));
    assert!(!ordered, "{orders:?}");
}

#[test]
fn a_regions_defence_takes_a_marked_regiment_but_gives_it_no_orders() {
    let mut w = testing::skirmish();
    rated_halves(&mut w);
    let ordered = |p: &Planner| {
        let mut memory = Vec::new();
        let picture = super::picture::Picture::new(&w, 1, &mut memory);
        let chosen = super::choosing::choose(p, &picture, vec![fight(1, false, 1000.0, &w)]);
        let on = chosen.serving.get(&Member::Organization(0)) == Some(&Key::Defend(1));
        let ordered = (chosen.orders.iter()).any(|c| c.organization() == Some(0));
        (on, ordered)
    };
    let mut p = planner(vec![mood()]);
    assert_eq!(ordered(&p), (true, true));
    p.serve(Member::Organization(0), Key::Defend(1));
    p.fighting.mark(&w, 0);
    assert_eq!(ordered(&p), (true, false));
}

/// `p` choosing among `goals` and its units' recover goals in `w`: the
/// orders it gives.
fn chooses(p: &mut Planner, w: &World, mut goals: Vec<super::planner::Goal>) -> Vec<Command> {
    let mut memory = Vec::new();
    let picture = super::picture::Picture::new(w, 1, &mut memory);
    goals.extend(super::fighting::recover(p, &picture));
    p.choose(&picture, goals).0
}

/// A mood whose units lock on to attacks only from their own region.
fn locks_on_there() -> Ego {
    let mut ego = mood();
    ego.goal_engine.combat.attack_commit_distance = 0;
    ego
}

fn sent(orders: &[Command], r: usize) -> bool {
    (orders.iter()).any(|o| {
        let to_region = matches!(o, Command::Move { .. });
        to_region && o.organization() == Some(r)
    })
}

// computer-players#recover-before-defence
#[test]
fn a_goal_sends_a_hurt_unit_put_on_it_to_recover_and_keeps_it() {
    let ours = 1;
    for attack in [false, true] {
        let w = hurt(0.2);
        let mut p = planner(vec![locks_on_there()]);
        let orders = chooses(&mut p, &w, vec![fight(0, attack, 1000.0, &w)]);
        let on = p.serving_of(ours).cloned();
        assert_eq!(on, Some(fight(0, attack, 1.0, &w).key));
        assert!(runs(&orders, ours) && !sent(&orders, ours), "{orders:?}");
        assert!(p.fighting.retreating(ours));
        // Whole again, only the attack's orders end its mark.
        let mut w = w;
        heal(&mut w, ours, 1.0);
        let orders = chooses(&mut p, &w, vec![fight(0, attack, 1000.0, &w)]);
        assert!(!runs(&orders, ours), "{orders:?}");
        assert_eq!(sent(&orders, ours), attack, "{orders:?}");
        assert_eq!(p.fighting.retreating(ours), !attack);
    }
}

// computer-players#retreat-mark
#[test]
fn a_unit_changing_goal_is_no_longer_marked() {
    let ours = 1;
    let mut w = hurt(1.0);
    let mut p = planner(vec![locks_on_there()]);
    p.serve(Member::Organization(ours), Key::Attack(1));
    p.fighting.mark(&w, ours);
    let orders = chooses(&mut p, &w, vec![fight(0, false, 1000.0, &w)]);
    assert_eq!(p.serving_of(ours), Some(&Key::Defend(0)));
    assert!(
        !p.fighting.retreating(ours) && sent(&orders, ours),
        "{orders:?}"
    );
    // Nor when reacting changes it.
    p.fighting.mark(&w, ours);
    p.serve(Member::Organization(ours), Key::Defend(0));
    assert!(p.fighting.retreating(ours));
    p.serve(Member::Organization(ours), Key::Defend(1));
    assert!(!p.fighting.retreating(ours));
    // Marked, it recovers until it's whole.
    heal(&mut w, ours, 0.9);
    p.fighting.mark(&w, ours);
    let orders = chooses(&mut p, &w, vec![fight(1, false, 1000.0, &w)]);
    assert!(runs(&orders, ours), "{orders:?}");
}

// computer-players#recover-before-defence
#[test]
fn an_attack_sends_a_unit_it_has_ordered_to_recover_only_for_more_than_it_loses() {
    let ours = 1;
    let w = hurt(0.2);
    // Its recover goal's priority is 500 × 0.8³.
    for (worth, recovers) in [(200.0, true), (1000.0, false)] {
        let mut p = planner(vec![locks_on_there()]);
        p.serve(Member::Organization(ours), Key::Attack(0));
        p.fighting.told([(ours, Told::Orders)].into());
        let orders = chooses(&mut p, &w, vec![fight(0, true, worth, &w)]);
        assert_eq!(p.serving_of(ours), Some(&Key::Attack(0)));
        assert_eq!(runs(&orders, ours), recovers, "{worth}: {orders:?}");
        assert_eq!(sent(&orders, ours), !recovers, "{worth}: {orders:?}");
        assert!(!p.fighting.retreating(ours));
    }
}

// computer-players#attack-commit-distance
#[test]
fn a_hurt_unit_locked_onto_an_attack_isnt_sent_to_recover() {
    let ours = 1;
    let w = hurt(0.2);
    // Its recover priority is above its loss, so only the lock keeps it.
    for ordered in [false, true] {
        let mut p = planner(vec![locks_on_there()]);
        p.serve(Member::Organization(ours), Key::Attack(1));
        if ordered {
            p.fighting.told([(ours, Told::Orders)].into());
        }
        let orders = chooses(&mut p, &w, vec![fight(1, true, 200.0, &w)]);
        assert_eq!(p.serving_of(ours), Some(&Key::Attack(1)));
        assert_eq!(runs(&orders, ours), !ordered, "{orders:?}");
        assert_eq!(sent(&orders, ours), ordered, "{orders:?}");
    }
}

// computer-players#recover-orders-counted
#[test]
fn a_regions_defence_sends_only_a_unit_with_a_target_to_recover_once_ordered() {
    let ours = 1;
    let w = hurt(0.2);
    for (told, recovers) in [(Told::Orders, false), (Told::Target(None), true)] {
        let mut p = planner(vec![mood()]);
        p.serve(Member::Organization(ours), Key::Defend(0));
        p.fighting.told([(ours, told.clone())].into());
        let orders = chooses(&mut p, &w, vec![fight(0, false, 200.0, &w)]);
        assert_eq!(runs(&orders, ours), recovers, "{told:?}: {orders:?}");
        // One with a target isn't ordered to the region either.
        assert_eq!(sent(&orders, ours), !recovers, "{told:?}: {orders:?}");
        assert_eq!(p.fighting.had(ours), Some(&told));
    }
}

// computer-players#recover-priority-compared
#[test]
fn an_attack_takes_a_unit_recovering_from_little_but_a_defence_sends_it_back() {
    let ours = 1;
    let w = hurt(0.6);
    for attack in [false, true] {
        let mut p = planner(vec![locks_on_there()]);
        p.serve(Member::Organization(ours), Key::Recover(ours));
        p.fighting.mark(&w, ours);
        // Ranked below its recover goal, which lets it go first.
        let orders = chooses(&mut p, &w, vec![fight(0, attack, 10.0, &w)]);
        assert_eq!(p.serving_of(ours), Some(&fight(0, attack, 1.0, &w).key));
        assert_eq!(runs(&orders, ours), !attack, "{orders:?}");
        assert_eq!(p.fighting.retreating(ours), !attack);
    }
}

// computer-players#recover-worth
#[test]
fn no_goal_takes_a_unit_off_its_recover_goal_before_thats_settled() {
    let ours = 1;
    let w = hurt(0.2);
    let mut p = planner(vec![locks_on_there()]);
    p.serve(Member::Organization(ours), Key::Recover(ours));
    p.fighting.mark(&w, ours);
    // With no builder by the time it's settled, the goal is dropped.
    chooses(&mut p, &w, vec![building_goal(vec![ours], None)]);
    assert_eq!(p.serving_of(ours), None);
    // One on no recover goal is taken.
    p.release(Member::Organization(ours));
    p.fighting.forget(ours);
    let mut memory = Vec::new();
    let picture = super::picture::Picture::new(&w, 1, &mut memory);
    let goal = building_goal(vec![ours], None);
    let key = goal.key.clone();
    p.choose(&picture, vec![goal]);
    assert_eq!(p.serving_of(ours), Some(&key));
}

// computer-players#settled-goal-reordering
#[test]
fn a_settled_goal_moves_past_its_neighbours_by_worth_until_one_it_cant_pass() {
    let moved = |stored: &[f32], at: usize| {
        let mut order: Vec<usize> = (0..stored.len()).collect();
        let drops = super::choosing::reorder(&mut order, at, stored);
        (order, drops)
    };
    // Down, stopping at the first that isn't worth more.
    assert_eq!(
        moved(&[500.0, 800.0, 300.0, 900.0], 0),
        (vec![1, 0, 2, 3], true)
    );
    assert_eq!(moved(&[500.0, 500.0, 900.0], 0), (vec![0, 1, 2], false));
    // Up, stopping at the first that isn't worth less, and then not down.
    assert_eq!(
        moved(&[100.0, 700.0, 300.0, 500.0, 900.0], 3),
        (vec![0, 1, 3, 2, 4], false)
    );
    assert_eq!(moved(&[500.0, 500.0], 1), (vec![0, 1], false));
}

/// `goals` as `p` settles them in `w`, before units are shared again.
fn settled(p: &Planner, w: &World, goals: Vec<Goal>) -> Vec<(Key, f32, Vec<Member>)> {
    let mut memory = Vec::new();
    let picture = super::picture::Picture::new(w, 1, &mut memory);
    super::choosing::settled(p, &picture, goals)
}

/// A defence in [`contested`] with `priority`, wanting its engineer and its
/// soldier, who's three quarters of what it wants, and a planner to which
/// how far they are makes no difference.
fn wants_both(priority: f32, w: &World) -> (Planner, Goal) {
    let mut ego = mood();
    ego.goal_engine.travel_time.travel_time_exponent = 0.0;
    let mut goal = fight(0, false, priority, w);
    let Work::Force { strength, .. } = &mut goal.work else {
        unreachable!()
    };
    strength.target = strength_of(w, 0) + strength_of(w, 2);
    strength.enough = strength.target;
    strength.exponent = 2.0;
    (planner(vec![ego]), goal)
}

// computer-players#another-turn
#[test]
fn a_goal_that_drops_picks_up_what_the_goals_it_fell_below_let_go() {
    let w = contested();
    let (mut p, both) = wants_both(2000.0, &w);
    // A site its engineer is at work on, which it can't pay for.
    let mut site = building_goal(vec![0], None);
    site.priority = 1500.0;
    site.cost = 1e9;
    let Work::Sent { order, .. } = &mut site.work else {
        unreachable!()
    };
    *order = Command::Repair {
        organization: 0,
        piece: Piece::Building(0),
    };
    p.serve(Member::Organization(0), site.key.clone());
    // The defence comes to 1125 without the engineer, so it goes after the
    // site.
    let [soldier, engineer] = [2, 0].map(Member::Organization);
    let expected = [
        (both.key.clone(), 2000.0, vec![soldier, engineer]),
        (site.key.clone(), 0.0, vec![]),
    ];
    assert_eq!(settled(&p, &w, vec![both, site]), expected);
}

// computer-players#unit-lost-after-last-turn
#[test]
fn a_goal_that_loses_a_unit_after_its_last_turn_keeps_its_place_and_worth() {
    let w = contested();
    let (p, both) = wants_both(2000.0, &w);
    // It gains a little more by the engineer than the 875 the defence loses.
    let mut site = building_goal(vec![0], None);
    site.priority = 900.0;
    let [soldier, engineer] = [2, 0].map(Member::Organization);
    let expected = [
        (both.key.clone(), 2000.0, vec![soldier]),
        (site.key.clone(), 900.0, vec![engineer]),
    ];
    assert_eq!(settled(&p, &w, vec![both, site]), expected);
}

// computer-players#carried-out-goals
#[test]
fn a_fight_nobody_joins_is_carried_out_with_nobody_to_order() {
    let mut w = two_riflemen();
    for o in &mut w.organizations {
        o.owner = 2;
    }
    let p = planner(vec![mood()]);
    let mut memory = Vec::new();
    let picture = super::picture::Picture::new(&w, 1, &mut memory);
    let chosen = super::choosing::choose(&p, &picture, vec![fight(0, false, 1000.0, &w)]);
    assert_eq!(chosen.orders, []);
    assert_eq!(chosen.carried, [Key::Defend(0)]);
}

// computer-players#allies-strength-counted
#[test]
fn a_unit_adds_only_its_own_strength_to_what_its_allies_give_a_fight() {
    let w = two_riflemen();
    let mut goal = fight(0, false, 1000.0, &w);
    let Work::Force { strength, .. } = &mut goal.work else {
        unreachable!()
    };
    (strength.target, strength.enough) = (100.0, 100.0);
    strength.allied = 50.0;
    assert_eq!(worths(&mood(), &w, &goal, &[]), [500.0]);
}

// computer-players#recover-whole-goal
#[test]
fn an_attack_left_too_weak_by_its_hurt_units_calls_them_all_back() {
    let (mut w, _, ours) = losing_fight(mood());
    w.organizations[ours].engaged.clear();
    let mut fresh = testing::raised_company(&mut w, 1);
    fresh.place([75.0, 60.0], [0.0, 1.0]);
    let fresh = w.add_organization(&fresh);
    // It wants more than the first of them.
    let mut goal = fight(0, true, 1000.0, &w);
    let super::planner::Work::Force { strength, .. } = &mut goal.work else {
        unreachable!()
    };
    strength.target = 1.0e6;
    let enemy = w.organizations.len() - 2;
    for (near, whole) in [(false, false), (true, true)] {
        let mut w = w.clone();
        if near {
            let at = w.regions.regions[0].centre;
            for u in w.organizations[enemy].units.clone() {
                w.units[u].position = at;
            }
            w.organizations[enemy].position = at;
        }
        let mut ego = locks_on_there();
        ego.goal_engine.offensive_cv.cv_advantage_target = if whole { 100.0 } else { 0.0 };
        let mut p = planner(vec![ego]);
        for r in [ours, fresh] {
            p.serve(Member::Organization(r), Key::Attack(0));
        }
        p.fighting.told([(fresh, Told::Orders)].into());
        let orders = chooses(&mut p, &w, vec![goal.clone()]);
        assert_eq!(p.serving_of(fresh), Some(&Key::Attack(0)));
        assert!(runs(&orders, ours), "{orders:?}");
        assert_eq!(runs(&orders, fresh), whole, "{orders:?}");
        assert_eq!(sent(&orders, fresh), !whole, "{orders:?}");
        // Only the one without orders is marked.
        assert!(p.fighting.retreating(ours) && !p.fighting.retreating(fresh));
    }
}

/// Has `p` choose attack `goal` for `units`, then has the first of them,
/// whole, made up to strength on it, unless `joined` is off: from then on
/// they've all had its orders.
fn attacks_made_up(p: &mut Planner, w: &mut World, goal: Goal, units: &[usize], joined: bool) {
    for &r in units {
        p.serve(Member::Organization(r), goal.key.clone());
    }
    p.carry(goal.key.clone());
    chooses(p, w, vec![goal.clone()]);
    p.carry(goal.key.clone());
    p.refresh_strength(w, 1);
    if joined {
        p.fighting.mark(w, units[0]);
        replaced(w, units[0]);
        super::fighting::react(p, w, 1);
        assert!(!p.fighting.retreating(units[0]));
    }
    p.fighting
        .told(units.iter().map(|&r| (r, Told::Orders)).collect());
}

// computer-players#recover-while-reacting
#[test]
fn an_attack_with_a_unit_made_up_sends_hurt_ones_to_recover_between_plans() {
    let ours = 1;
    // Its recover goal's priority is 500 × 0.8³. Taking it off the attack
    // loses that a fifth of its worth: what's left of the strength the plan
    // counted it at.
    for (worth, joined, recovers) in [
        (200.0, true, true),
        (2000.0, true, false),
        (200.0, false, false),
    ] {
        let mut w = hurt(1.0);
        let mut p = planner(vec![locks_on_there()]);
        let mut goal = fight(0, true, worth, &w);
        let Work::Force { strength, .. } = &mut goal.work else {
            unreachable!()
        };
        strength.target = strength_of(&w, ours);
        strength.enough = strength.target;
        attacks_made_up(&mut p, &mut w, goal, &[ours], joined);
        heal(&mut w, ours, 0.2);
        for _ in 0..2 {
            let orders = super::fighting::react(&mut p, &w, 1);
            assert!(!runs(&orders, ours), "{worth}: {orders:?}");
            assert_eq!(p.fighting.holds(ours), recovers, "{worth}");
            assert!(!p.fighting.retreating(ours));
            assert_eq!(p.serving_of(ours), Some(&Key::Attack(0)));
        }
    }
}

// computer-players#thing-control-off
#[test]
fn a_recover_order_held_for_a_unit_switched_off_is_dropped() {
    let ours = 1;
    let mut w = hurt(1.0);
    let mut p = planner(vec![locks_on_there()]);
    let mut goal = fight(0, true, 200.0, &w);
    let Work::Force { strength, .. } = &mut goal.work else {
        unreachable!()
    };
    strength.target = strength_of(&w, ours);
    strength.enough = strength.target;
    attacks_made_up(&mut p, &mut w, goal, &[ours], true);
    heal(&mut w, ours, 0.2);
    super::fighting::react(&mut p, &w, 1);
    assert!(p.fighting.holds(ours));
    let id = w.organizations[ours].id;
    w.triggers.computer.off_for_things.insert(id);
    let orders = p.thought(&w, 1);
    let ordered = orders.iter().any(|c| c.organization() == Some(ours));
    assert!(!ordered, "{orders:?}");
    assert!(!p.fighting.holds(ours));
}

/// What the organization at `r` counts for in a fight.
fn strength_of(w: &World, r: usize) -> f32 {
    super::choosing::strength(w, &mood().goal_engine.combat, r)
}

/// [`strips`] with a unit of player 1's in the first and an enemy in the
/// second.
fn facing() -> World {
    strips(&[1, 2], &[(0, 5.0), (1, 5.0)])
}

/// The attack on the enemy of [`facing`] itself, worth `priority`.
fn on_the_enemy(priority: f32, w: &World) -> Goal {
    Goal {
        key: Key::AttackThing(Piece::Organization(1)),
        ..fight(1, true, priority, w)
    }
}

/// How many times over each of the fights `keys` counts the unit of
/// [`facing`], put on `from` before `p` chooses among `goals`.
fn counted(from: Key, goals: Vec<Goal>, keys: &[Key]) -> (Option<Key>, Vec<f32>) {
    let w = facing();
    let mut p = planner(vec![mood()]);
    p.serve(Member::Organization(0), from);
    chooses(&mut p, &w, goals);
    let times = |k| p.fights().strength(k).unwrap() / strength_of(&w, 0);
    (p.serving_of(0).cloned(), keys.iter().map(times).collect())
}

// computer-players#linked-goals
#[test]
fn a_things_goal_counts_the_regions_goals_near_it_but_not_they_it() {
    let w = facing();
    let (region, thing) = (Key::Attack(1), on_the_enemy(1.0, &w).key);
    let keys = [region.clone(), thing.clone()];
    // Neither gains by a unit from the other: the first to be settled has it.
    let stays = |from: &Key, a: f32, b: f32| {
        let goals = vec![fight(1, true, a, &w), on_the_enemy(b, &w)];
        let (on, times) = counted(from.clone(), goals, &keys);
        assert_eq!(on.as_ref(), Some(from));
        times
    };
    assert_eq!(stays(&region, 1000.0, 1.0), [1.0, 1.0]);
    assert_eq!(stays(&thing, 1.0, 1000.0), [0.0, 1.0]);
}

// computer-players#linked-strength-changes
#[test]
fn a_unit_counts_twice_or_not_at_all_as_it_moves_to_or_from_a_things_goal() {
    let w = facing();
    let (region, thing) = (Key::Attack(1), on_the_enemy(1.0, &w).key);
    let keys = [region.clone(), thing.clone()];
    let moved = |from: &Key, to: &Key| {
        let mut p = planner(vec![mood()]);
        p.serve(Member::Organization(0), from.clone());
        let goals = vec![fight(1, true, 10.0, &w), on_the_enemy(10.0, &w)];
        chooses(&mut p, &w, goals);
        assert_eq!(p.serving_of(0), Some(from));
        p.go_over(&w, 0, to.clone());
        (keys.each_ref()).map(|k| p.fights().strength(k).unwrap() / strength_of(&w, 0))
    };
    assert_eq!(moved(&region, &thing), [1.0, 2.0]);
    assert_eq!(moved(&region, &Key::Recover(0)), [0.0, 1.0]);
    assert_eq!(moved(&thing, &Key::Recover(0)), [-1.0, 0.0]);
    assert_eq!(moved(&thing, &region), [0.0, 0.0]);
}

// computer-players#linked-goals
#[test]
fn a_things_goal_keeps_its_links_wherever_the_thing_goes_until_its_flares_end() {
    let mut w = facing();
    let mut p = planner(vec![mood()]);
    let goal = on_the_enemy(1.0, &w);
    let mut made_in = |w: &World, goals: &[Goal]| {
        let mut memory = Vec::new();
        let picture = super::picture::Picture::new(w, 1, &mut memory);
        p.fighting.make(&picture, goals);
        p.fighting.made_in(&goal.key)
    };
    let flared = [on_the_enemy(1.0, &w)];
    assert_eq!(made_in(&w, &flared), Some(1));
    let there = [w.regions.regions[3].centre[0], 5.0];
    testing::shift(&mut w, 1, there);
    assert_eq!(made_in(&w, &flared), Some(1));
    made_in(&w, &[]);
    assert_eq!(made_in(&w, &flared), Some(3));
}

// computer-players#idle-goal-strength
#[test]
fn a_flared_things_units_come_off_the_fights_near_it_as_its_flares_end() {
    let unpacked = Some(crate::Left::Unpacked(0.0));
    // Still there, dead, or unpacked into its building.
    for (died, left, gone) in [
        (None, None, false),
        (Some(0.0), None, true),
        (None, unpacked, false),
    ] {
        let mut w = facing();
        let mut p = planner(vec![mood()]);
        let thing = on_the_enemy(1000.0, &w);
        p.serve(Member::Organization(0), thing.key.clone());
        let plan = |p: &mut Planner, w: &World, goals: &[Goal]| {
            let mut memory = Vec::new();
            let picture = super::picture::Picture::new(w, 1, &mut memory);
            p.fighting.make(&picture, goals);
            let region = vec![fight(1, true, 10.0, w)];
            super::choosing::strength_at_start(p, &picture, region)[0]
        };
        plan(&mut p, &w, &[thing]);
        for u in w.organizations[1].units.clone() {
            w.units[u].died = died;
            w.units[u].left = left;
        }
        let short = if gone { 0.0 } else { -strength_of(&w, 0) };
        assert_eq!(plan(&mut p, &w, &[]), short, "{died:?} {left:?}");
    }
}

// computer-players#idle-goal-strength
#[test]
fn a_regions_goal_gone_idle_leaves_its_units_in_the_worths_reckoned_before_it() {
    let w = facing();
    let worth = |others: &[Key]| {
        let mut p = planner(vec![mood()]);
        p.serve(Member::Organization(0), Key::Attack(0));
        p.rank_last(others);
        let mut goal = fight(1, true, 1000.0, &w);
        let Work::Force { strength, .. } = &mut goal.work else {
            unreachable!()
        };
        strength.target = strength_of(&w, 0);
        strength.enough = strength.target;
        let mut memory = Vec::new();
        let picture = super::picture::Picture::new(&w, 1, &mut memory);
        super::choosing::stored_at_start(&p, &picture, vec![goal])[0]
    };
    let (idle, near) = (Key::Attack(0), Key::Attack(1));
    // An attack with no units of its own has the least congruency.
    let least = mood().goal_engine.combat.congruency_min_multiplier;
    assert_eq!(worth(std::slice::from_ref(&idle)), 1000.0 * least);
    assert_eq!(worth(&[near.clone(), idle.clone()]), 1000.0 * least);
    assert!(worth(&[idle, near]) < 1.0);
}

// computer-players#recover-orders-held
#[test]
fn recover_orders_given_between_plans_go_out_ahead_of_the_next_plans() {
    let ours = 1;
    for (worth, attacks) in [(200.0, false), (1000.0, true)] {
        let mut w = hurt(1.0);
        let mut p = planner(vec![locks_on_there()]);
        let goal = fight(0, true, 200.0, &w);
        attacks_made_up(&mut p, &mut w, goal, &[ours], true);
        // It's on its way already, which the held orders would end.
        let to = w.regions.regions[0].centre;
        let attack = Command::Move {
            organization: ours,
            to,
            facing: None,
        };
        w.apply(1, attack.clone()).unwrap();
        heal(&mut w, ours, 0.2);
        for _ in 0..2 {
            super::fighting::react(&mut p, &w, 1);
        }
        let orders = chooses(&mut p, &w, vec![fight(0, true, worth, &w)]);
        assert!(runs(&orders[..1], ours) && runs(&orders[1..2], ours));
        assert_eq!(orders.last() == Some(&attack), attacks, "{orders:?}");
        // They go out once.
        assert!(!p.fighting.holds(ours));
    }
}

// computer-players#recover-while-reacting
#[test]
fn an_attack_called_back_whole_between_plans_shares_out_no_targets() {
    let pursues = |orders: &[Command], r: usize| {
        (orders.iter())
            .any(|o| matches!(*o, Command::Pursue { organization, .. } if organization == r))
    };
    for whole in [false, true] {
        let (mut w, _, ours) = losing_fight(mood());
        w.organizations[ours].engaged.clear();
        let mut fresh = testing::raised_company(&mut w, 1);
        fresh.place([75.0, 60.0], [0.0, 1.0]);
        let fresh = w.add_organization(&fresh);
        // The enemy stands in the region attacked.
        let enemy = fresh - 1;
        w.organizations[enemy].engaged.clear();
        let at = w.regions.regions[0].centre;
        for u in w.organizations[enemy].units.clone() {
            w.units[u].position = at;
        }
        w.organizations[enemy].position = at;
        for u in [ours, fresh, enemy]
            .map(|r| w.organizations[r].units.clone())
            .concat()
        {
            w.units[u].fighter = Some(testing::soldier(vec![testing::rifle(12.0, 10.0)]));
        }
        for r in [ours, fresh, enemy] {
            heal(&mut w, r, 1.0);
        }
        let mut ego = locks_on_there();
        ego.goal_engine.offensive_cv.cv_advantage_target = if whole { 100.0 } else { 0.0 };
        ego.reactive_ai.min_attack_advantage = 0.01;
        ego.reactive_ai.max_attack_advantage = 100.0;
        let mut p = planner(vec![ego]);
        let goal = fight(0, true, 1.0, &w);
        attacks_made_up(&mut p, &mut w, goal, &[ours, fresh], true);
        heal(&mut w, ours, 0.2);
        let orders = super::fighting::react(&mut p, &w, 1);
        assert!(!runs(&orders, ours), "{orders:?}");
        assert!(p.fighting.holds(ours));
        assert_eq!(p.fighting.holds(fresh), whole);
        // Sent on its priority alone, the hurt one is given a target too.
        for r in [ours, fresh] {
            assert_eq!(pursues(&orders, r), !whole, "{orders:?}");
            assert!(!p.fighting.retreating(r));
        }
    }
}

// computer-players#recover-before-defence
#[test]
fn a_hurt_builder_whose_site_was_placed_since_its_order_isnt_sent_to_recover() {
    let mut p = planner(vec![likes_bunkers()]);
    let mut w = abandoned_site(&mut p);
    uses_supply(&mut w, 0);
    heal(&mut w, 0, 0.2);
    let o = &mut w.organizations[0];
    (o.morale, o.morale_max) = (10.0, 100.0);
    let Piece::Building(site) = site_of(&w) else {
        unreachable!()
    };
    let at = w.buildings[site].position;
    let region = w.regions.at(at).unwrap();
    let goal = Goal {
        key: Key::Construct(region),
        priority: 1000.0,
        cost: 0.0,
        work: Work::Sent {
            workers: vec![0],
            region,
            order: Command::Build {
                organization: 0,
                template: w.buildings[site].template.clone(),
                at,
                facing: [0.0, 1.0],
            },
            busy: Vec::new(),
            bonus: 0.0,
            strength: None,
        },
    };
    chooses(&mut p, &w, vec![goal]);
    assert_eq!(p.serving_of(0), Some(&Key::Construct(region)));
    assert!(!p.fighting.retreating(0));
}

/// Has the organization at `r` be one that uses supply.
fn uses_supply(w: &mut World, r: usize) {
    let template = w.organizations[r].template.clone();
    (w.rules.logistics).insert(template, testing::logistics(None));
    assert!(!w.lone(r));
}

// computer-players#recover-before-defence
#[test]
fn an_explore_goal_sends_its_hurt_explorer_to_recover_and_keeps_it() {
    let mut w = fogged_allies();
    uses_supply(&mut w, 0);
    heal(&mut w, 0, 0.2);
    // Its morale is critical, so it can recover with no supply to go to.
    let o = &mut w.organizations[0];
    (o.morale, o.morale_max) = (10.0, 100.0);
    let mut p = planner(vec![exploring_mood()]);
    let orders = p.thought(&w, 1);
    assert!(matches!(p.serving_of(0), Some(Key::Explore(_))));
    assert!(p.fighting.retreating(0) && !explores(&orders), "{orders:?}");
}

// computer-players#recover-before-defence
#[test]
fn a_hurt_builder_is_sent_to_recover_only_before_its_site_is_placed() {
    use super::planner::{Goal, Work};
    let mut w = builder();
    uses_supply(&mut w, 0);
    heal(&mut w, 0, 0.2);
    // Its morale is critical, so it can recover anywhere.
    let o = &mut w.organizations[0];
    (o.morale, o.morale_max) = (10.0, 100.0);
    let build = Command::Build {
        organization: 0,
        template: "bunker".into(),
        at: [20.0, 20.0],
        facing: [0.0, 1.0],
    };
    let repair = Command::Repair {
        organization: 0,
        piece: Piece::Building(0),
    };
    for (order, recovers) in [(build, true), (repair, false)] {
        let mut p = planner(vec![mood()]);
        let goal = Goal {
            key: Key::Construct(0),
            priority: 1000.0,
            cost: 0.0,
            work: Work::Sent {
                workers: vec![0],
                region: 0,
                order,
                busy: Vec::new(),
                bonus: 0.0,
                strength: None,
            },
        };
        chooses(&mut p, &w, vec![goal]);
        assert_eq!(p.serving_of(0), Some(&Key::Construct(0)));
        assert_eq!(p.fighting.retreating(0), recovers);
    }
}

// computer-players#recover-place
#[test]
fn a_unit_in_supply_goes_elsewhere_to_recover_only_when_a_goal_sends_it() {
    let mut w = hurt(0.2);
    let ours = 1;
    let provider = w.buildings.iter().position(|b| b.supply.zone.is_some());
    let at = w.buildings[provider.unwrap()].position;
    let at = [at[0] + 6.0, at[1] + 6.0];
    for u in w.organizations[ours].units.clone() {
        w.units[u].position = at;
    }
    w.organizations[ours].position = at;
    assert!(w.supplied(1, w.centre(ours)));
    let order = |from| {
        let mut p = planner(vec![mood()]);
        super::fighting::recover_order(&mut p, &w, 1, ours, from)
    };
    assert_eq!(order(None), None);
    let run = order(Some(w.regions.regions[0].centre));
    assert!(matches!(run, Some(Command::Run { .. })), "{run:?}");
}

// computer-players#recover-place
#[test]
fn a_unit_run_down_as_it_recovers_chooses_a_new_place() {
    let (mut w, mut p, ours) = losing_fight(mood());
    // Running, it's on nothing itself.
    w.organizations[ours].engaged.clear();
    let mut place = |w: &World| {
        super::fighting::recover_order(&mut p, w, 1, ours, None);
        p.fighting.recovering_at(ours).unwrap()
    };
    let first = place(&w);
    let second = place(&w);
    assert_ne!(first, second);
    for o in &mut w.organizations {
        o.engaged.clear();
    }
    assert_eq!(place(&w), second, "with nothing on it, it keeps its place");
}

// computer-players#recover-orders
#[test]
fn a_unit_with_nowhere_to_recover_routs_from_what_is_on_it() {
    let (mut w, mut p, ours) = losing_fight(mood());
    unsupplied(&mut w);
    w.organizations[ours].engaged.clear();
    let mut order = |w: &World| super::fighting::recover_order(&mut p, w, 1, ours, None);
    let organization = ours;
    assert_eq!(order(&w), Some(Command::Rout { organization }));
    for o in &mut w.organizations {
        o.engaged.clear();
    }
    assert_eq!(order(&w), Some(Command::Stop { organization }));
}

// computer-players#recover-orders
#[test]
fn a_unit_already_headed_near_its_place_is_sent_there_all_the_same() {
    let (mut w, mut p, ours) = losing_fight(mood());
    for o in &mut w.organizations {
        o.engaged.clear();
    }
    let mut order = |w: &World| super::fighting::recover_order(&mut p, w, 1, ours, None);
    let Some(Command::Run { to, .. }) = order(&w) else {
        panic!("it has a place to go to");
    };
    w.organizations[ours].position = [to[0] + 5.0, to[1]];
    assert!(crate::within(w.destination(ours), to, 10.0));
    assert!(matches!(order(&w), Some(Command::Run { to: at, .. }) if at == to));
}

// computer-players#return-to-fight
#[test]
fn a_recovering_unit_is_ordered_again_only_right_on_its_place_while_its_supply_stands() {
    let (mut w, mut p, ours) = losing_fight(mood());
    super::fighting::react(&mut p, &w, 1);
    let to = p.fighting.recovering_at(ours).unwrap();
    let again = |p: &mut Planner, w: &World| -> Vec<Command> {
        let orders = super::fighting::react(p, w, 1);
        (orders.into_iter())
            .filter(|c| c.organization() == Some(ours))
            .collect()
    };
    // Arrived, but not right on it, even under fire.
    w.organizations[ours].banner.at = [to[0] + 0.25, to[1]];
    assert_eq!(again(&mut p, &w), []);
    w.organizations[ours].banner.at = to;
    let mut quiet = w.clone();
    for o in &mut quiet.organizations {
        o.engaged.clear();
    }
    let stop = Command::Stop { organization: ours };
    assert_eq!(again(&mut p, &quiet), [stop]);
    assert!(runs(&again(&mut p, &w), ours));
    assert_ne!(p.fighting.recovering_at(ours), Some(to));
}

// computer-players#return-to-fight
#[test]
fn a_recovering_unit_left_with_no_place_looks_for_one_at_each_reacting_think() {
    let (mut w, mut p, ours) = losing_fight(mood());
    super::fighting::react(&mut p, &w, 1);
    // Every point it tries lies in an enemy's guard zone.
    let mut nowhere = w.clone();
    nowhere.organizations[ours].banner.at = p.fighting.recovering_at(ours).unwrap();
    let foe = nowhere.organizations.len() - 1;
    let foe = nowhere.units[nowhere.organizations[foe].units[0]]
        .template
        .clone();
    nowhere.rules.guard_zones.insert(foe, 1000.0);
    let orders = super::fighting::react(&mut p, &nowhere, 1);
    assert!(
        orders.contains(&Command::Rout { organization: ours }),
        "{orders:?}"
    );
    assert_eq!(p.fighting.recovering_at(ours), None);
    w.organizations[ours].engaged.clear();
    let orders = super::fighting::react(&mut p, &w, 1);
    assert!(runs(&orders, ours), "{orders:?}");
}

// computer-players#return-to-fight
#[test]
fn a_recovering_unit_whose_provider_is_gone_keeps_a_place_still_in_supply() {
    let (mut w, mut p, ours) = losing_fight(mood());
    super::fighting::react(&mut p, &w, 1);
    let to = p.fighting.recovering_at(ours).unwrap();
    for o in &mut w.organizations {
        o.engaged.clear();
    }
    let house = w.buildings[0].clone();
    w.add_buildings(&[testing::building(95, 1, house.position)]);
    let other = w.buildings.len() - 1;
    w.buildings[other].supply = house.supply.clone();
    w.buildings[0].supply.zone = None;
    w.buildings[0].state = crate::State::Destroyed(w.time);
    assert!(w.supplied(1, to));
    let orders = super::fighting::react(&mut p, &w, 1);
    assert!(runs(&orders, ours), "{orders:?}");
    assert_eq!(p.fighting.recovering_at(ours), Some(to));
}

#[test]
fn a_marked_regiment_on_no_goal_stays_marked() {
    let (mut w, _, ours) = losing_fight(mood());
    w.organizations[ours].engaged.clear();
    heal(&mut w, ours, 1.0);
    let mut p = planner(vec![mood()]);
    p.fighting.mark(&w, ours);
    replaced(&mut w, ours);
    super::fighting::react(&mut p, &w, 1);
    assert!(p.fighting.retreating(ours));
}

#[test]
fn a_marked_regiment_made_up_while_still_hurt_stays_marked() {
    let (mut w, mut p, ours) = losing_fight(mood());
    w.organizations[ours].engaged.clear();
    p.fighting.mark(&w, ours);
    replaced(&mut w, ours);
    super::fighting::react(&mut p, &w, 1);
    assert!(p.fighting.retreating(ours));
}

/// A whole regiment of its own, unpacking at its spot and serving an
/// attack goal, shelled by an enemy's regiment a moment ago.
fn shelled_unpacking() -> (World, Planner, usize) {
    let mut w = hurt(1.0);
    w.sides = testing::at_war();
    let ours = 1;
    let mut enemy = testing::raised_company(&mut w, 2);
    enemy.place([20.0, 20.0], [0.0, 1.0]);
    let enemy = w.add_organization(&enemy);
    w.organizations[ours].task.unpack_again = Some(0);
    w.organizations[ours].bombarded.push(crate::Bombarder {
        by: crate::Piece::Organization(enemy),
        time: w.time,
        length: 1.0,
    });
    let mut p = planner(vec![mood()]);
    p.serve(Member::Organization(ours), Key::Attack(0));
    (w, p, ours)
}

#[test]
fn a_bombarded_regiment_that_cant_move_goes_over_to_its_recover_goal() {
    let (w, mut p, ours) = shelled_unpacking();
    let orders = super::fighting::react(&mut p, &w, 1);
    assert_eq!(p.serving_of(ours), Some(&Key::Recover(ours)));
    assert!(p.fighting.retreating(ours));
    // Unpacking, it refuses them once they go out.
    let run = orders.iter().find(|c| c.organization() == Some(ours));
    assert!(w.check(1, run.unwrap()).is_err(), "{orders:?}");
}

/// A Division HQ of player 1's standing unpacked, its building serving an
/// attack goal, shelled by an enemy's regiment a moment ago.
fn shelled_hq() -> (World, Planner, usize) {
    let mut w = hurt(1.0);
    w.sides = testing::at_war();
    let mut enemy = testing::raised_company(&mut w, 2);
    enemy.place([20.0, 20.0], [0.0, 1.0]);
    let enemy = w.add_organization(&enemy);
    w.buildings[0].owner = 1;
    let hq = testing::stored_hq(&mut w);
    let gun = crate::Target::Unit(w.organizations[enemy].units[0]);
    w.shell(crate::Piece::Building(0), gun, 4.0);
    let mut p = planner(vec![mood()]);
    p.serve(Member::Building(0), Key::Attack(0));
    (w, p, hq)
}

#[test]
fn a_bombarded_division_hq_goes_over_to_its_recover_goal_only_as_it_first_unpacks() {
    // On the map as a truck when it's first looked at.
    let (mut w, mut p, hq) = shelled_hq();
    let into = w.organizations[hq].unpacked_into.take();
    super::fighting::watch(&mut p, &w, 1);
    w.organizations[hq].unpacked_into = into;
    let times = Some((w.time, w.time + 10.0));
    w.buildings[0].unpacking = times;
    super::fighting::watch(&mut p, &w, 1);
    let orders = super::fighting::react(&mut p, &w, 1);
    assert_eq!(p.serving_of(hq), Some(&Key::Recover(hq)));
    assert!(p.fighting.retreating(hq));
    assert_eq!(p.served(Member::Building(0)), None);
    // It can't move, so nothing is sent.
    assert!(!orders.iter().any(|o| o.organization() == Some(hq)));
    // Unpacked, it has no such goal, nor once it packs or unpacks again.
    w.buildings[0].unpacking = None;
    super::fighting::watch(&mut p, &w, 1);
    assert_eq!(p.serving_of(hq), None);
    for (packing, unpacking) in [(None, None), (times, None), (None, times)] {
        (w.buildings[0].packing, w.buildings[0].unpacking) = (packing, unpacking);
        super::fighting::watch(&mut p, &w, 1);
        super::fighting::react(&mut p, &w, 1);
        assert_eq!(p.serving_of(hq), None);
    }
}

#[test]
fn a_division_hq_stays_on_its_goal_when_not_shelled_or_not_the_computers_to_order() {
    let stays = |change: fn(&mut World, usize)| {
        let (mut w, mut p, hq) = shelled_hq();
        change(&mut w, hq);
        super::fighting::react(&mut p, &w, 1);
        assert_eq!(p.serving_of(hq), None);
        assert_eq!(p.served(Member::Building(0)), Some(&Key::Attack(0)));
    };
    stays(|w, hq| w.organizations[hq].bombarded.clear());
    stays(|w, hq| {
        let id = w.organizations[hq].id;
        w.triggers.computer.off_for_things.insert(id);
    });
}

#[test]
fn a_bombarded_regiment_stays_on_its_goal_while_it_can_move() {
    let (mut w, mut p, ours) = shelled_unpacking();
    w.organizations[ours].task.unpack_again = None;
    super::fighting::react(&mut p, &w, 1);
    assert_eq!(p.serving_of(ours), Some(&Key::Attack(0)));
}

#[test]
fn a_bombarded_regiment_that_cant_move_stays_on_its_goal_until_an_order_goes_out_to_it() {
    let serves = |given: &[Command], sent: &[Command]| {
        let (w, mut p, ours) = shelled_unpacking();
        p.fighting.given(given);
        for order in sent {
            p.fighting.sent(order);
        }
        super::fighting::react(&mut p, &w, 1);
        p.serving_of(ours).cloned()
    };
    let stop = |organization| Command::Stop { organization };
    let formation = Command::Formation {
        organization: 1,
        formation: 0,
    };
    let both = Command::Group {
        orders: vec![stop(0), stop(1)],
        selection: None,
    };
    assert_eq!(serves(&[stop(0)], &[]), Some(Key::Recover(1)));
    for order in [stop(1), formation.clone(), both] {
        assert_eq!(serves(&[order], &[]), Some(Key::Attack(0)));
    }
    // Any one going out will do, with others still to come.
    let two = [stop(1), formation];
    assert_eq!(serves(&two, &two[..1]), Some(Key::Recover(1)));
    assert_eq!(serves(&two, &[stop(0)]), Some(Key::Attack(0)));
}

#[test]
fn a_regiment_that_cant_move_stays_on_its_goal_once_the_shelling_is_forgotten() {
    let (mut w, mut p, ours) = shelled_unpacking();
    w.time += 1.0;
    super::fighting::react(&mut p, &w, 1);
    assert_eq!(p.serving_of(ours), Some(&Key::Attack(0)));
}

#[test]
fn a_regiment_that_cant_move_stays_on_its_goal_once_its_bombarder_is_gone() {
    let (mut w, mut p, ours) = shelled_unpacking();
    let enemy = w.organizations.len() - 1;
    for u in w.organizations[enemy].units.clone() {
        w.units[u].died = Some(w.time);
    }
    super::fighting::react(&mut p, &w, 1);
    assert_eq!(p.serving_of(ours), Some(&Key::Attack(0)));
}

#[test]
fn a_bombarded_regiment_that_cant_move_stays_on_its_goal_while_engaged() {
    let (mut w, mut p, ours) = shelled_unpacking();
    let enemy = w.organizations.len() - 1;
    w.organizations[ours].engaged = vec![crate::Piece::Organization(enemy)];
    super::fighting::react(&mut p, &w, 1);
    assert_ne!(p.serving_of(ours), Some(&Key::Recover(ours)));
}

/// [`mood`] giving as the data's defaults have it, exactly a tenth of
/// what it has over its ally.
fn gives() -> Ego {
    let mut ego = mood();
    ego.goal_engine.give = Default::default();
    ego.goal_engine
        .give
        .resource_without_request_give_amount_fuzzy_factor = 0.0;
    ego
}

/// [`base`] with player 1 holding `mine` and its ally, player 3,
/// `theirs`, and their enemy, player 2, nothing.
fn rich_ally(mine: f32, theirs: f32) -> World {
    let mut w = base();
    w.sides = testing::at_war();
    w.set_stockpile(1, mine);
    w.set_stockpile(3, theirs);
    w
}

fn gifts(orders: &[Command]) -> Vec<&Command> {
    (orders.iter())
        .filter(|o| matches!(o, Command::GiveResources { .. }))
        .collect()
}

#[test]
fn it_gives_an_ally_much_poorer_than_it_a_share_of_the_difference() {
    let orders = planner(vec![gives()]).thought(&rich_ally(1000.0, 100.0), 1);
    let given = Command::GiveResources {
        to: 3,
        amount: 90.0,
    };
    assert_eq!(gifts(&orders), [&given]);
}

#[test]
fn it_gives_nothing_to_an_ally_as_rich() {
    // It earns more, though not enough to make up for 200 money.
    let orders = planner(vec![gives()]).thought(&rich_ally(1000.0, 1000.0), 1);
    assert_eq!(gifts(&orders), Vec::<&Command>::new());
}

#[test]
fn its_gifts_go_at_once_apart_from_its_capped_orders() {
    let mut profile = profile(vec![gives()]);
    profile.max_ge_commands = 0;
    let mut p = Planner::new(Arc::new(profile), 1, 0.0);
    let batches = p.think(&rich_ally(1000.0, 100.0), 1, &mut Turns::default());
    let gift = (batches.iter()).find(|b| !gifts(&b.orders).is_empty());
    let gift = gift.expect("a gift");
    assert_eq!((gift.orders.len(), gift.wait, gift.step), (1, 0.0, 0.0));
}

#[test]
fn a_gift_is_cut_to_the_money_left_once_the_goals_above_it_are_paid() {
    use super::giving::gift;
    let given = |amount| Some(Command::GiveResources { to: 3, amount });
    assert_eq!(gift(3, 100.0, 250.0), given(100.0));
    assert_eq!(gift(3, 100.0, 40.7), given(40.0));
    assert_eq!(gift(3, 100.0, 0.5), None);
    assert_eq!(gift(3, 0.0, 250.0), None);
}

/// Has player 3 ask player 1 for `amount` money.
fn ask(w: &mut World, amount: f32) {
    let ask = Command::RequestResources { to: 1, amount };
    assert_eq!(w.apply(3, ask), Ok(()));
}

/// The priority `p`'s goal to give player 3 money has in `w`, and how
/// much it gives.
fn weighed_gift(p: &mut Planner, w: &World) -> (f32, f32) {
    let mut known = Vec::new();
    let goals = super::giving::goals(p, &super::picture::Picture::new(w, 1, &mut known));
    let [goal] = &goals[..] else {
        panic!("{goals:?}")
    };
    let Work::Gift { amount, .. } = goal.work else {
        panic!("{goal:?}")
    };
    (goal.priority, amount)
}

#[test]
fn a_request_is_weighed_once_by_its_own_base_and_what_it_asks_for() {
    let mut w = rich_ally(1000.0, 100.0);
    let mut p = planner(vec![gives()]);
    p.giving.watch(&w, 1);
    let (unasked, share) = weighed_gift(&mut p, &w);
    assert_eq!(share, 90.0);
    ask(&mut w, 500.0);
    // A later request replaces it.
    ask(&mut w, 50.0);
    p.giving.watch(&w, 1);
    let (asked, amount) = weighed_gift(&mut p, &w);
    assert_eq!(amount, 50.0);
    // 100 from the higher base, and twice (100 - 1000) x 0.1 - 50.
    assert!((asked - unasked - (100.0 - 280.0)).abs() < 0.01);
    // Then it's forgotten.
    p.giving.watch(&w, 1);
    assert_eq!(weighed_gift(&mut p, &w), (unasked, 90.0));
}

#[test]
fn it_gives_an_ally_exactly_what_it_asks_for() {
    let mut w = rich_ally(1000.0, 100.0);
    let mut p = planner(vec![gives()]);
    p.giving.watch(&w, 1);
    ask(&mut w, 50.0);
    let given = Command::GiveResources {
        to: 3,
        amount: 50.0,
    };
    assert_eq!(gifts(&p.thought(&w, 1)), [&given]);
}

#[test]
fn it_answers_nothing_asked_before_it_began() {
    let mut w = rich_ally(1000.0, 100.0);
    ask(&mut w, 50.0);
    let given = Command::GiveResources {
        to: 3,
        amount: 90.0,
    };
    assert_eq!(gifts(&planner(vec![gives()]).thought(&w, 1)), [&given]);
}

#[test]
fn a_request_is_held_over_only_when_theres_no_money_left() {
    // Whatever it has, it's to be carried out.
    let mut ego = gives();
    ego.goal_engine.give.resource_with_request_base_priority = 10000.0;
    let mut p = planner(vec![ego]);
    let mut w = rich_ally(0.0, 0.0);
    p.giving.watch(&w, 1);
    ask(&mut w, 50.0);
    assert_eq!(gifts(&p.thought(&w, 1)), Vec::<&Command>::new());
    assert!(p.carried_out(&Key::Give(3)));
    // It gives what it can once it has some, and that's the end of it.
    w.set_stockpile(1, 20.0);
    w.time += 1000.0;
    let given = Command::GiveResources {
        to: 3,
        amount: 20.0,
    };
    assert_eq!(gifts(&p.thought(&w, 1)), [&given]);
    assert!(!p.carried_out(&Key::Give(3)));
    w.time += 1000.0;
    assert_eq!(gifts(&p.thought(&w, 1)), Vec::<&Command>::new());
}

/// [`base`] with player 1 holding three tributable houses and `mine`, and
/// its ally, player 3, nothing.
fn asked_for_a_house(mine: f32) -> (World, Planner) {
    let houses = [10.0, 20.0, 30.0].map(|x| testing::building(x as u32, 1, [x, 10.0]));
    let mut w = testing::siege(&houses);
    halves(&mut w);
    w.sides = testing::at_war();
    w.set_stockpile(1, mine);
    w.rules.tributable.insert(Id::from("house"));
    for b in &mut w.buildings {
        b.fighter.targetable = true;
    }
    (w, planner(vec![gives()]))
}

fn ask_for(w: &mut World, piece: Piece) {
    let asked = crate::Asked::Thing(piece);
    let ask = Command::RequestBuilding { to: 1, asked };
    assert_eq!(w.apply(3, ask), Ok(()));
}

fn given_buildings(orders: &[Command]) -> Vec<usize> {
    (orders.iter())
        .filter_map(|o| match o {
            Command::GiveBuilding { to: 3, building } => Some(*building),
            _ => None,
        })
        .collect()
}

/// The priority and work of `p`'s goals to give things in `w`.
fn thing_goals(p: &mut Planner, w: &World) -> Vec<Goal> {
    p.giving.watch(w, 1);
    let mut known = Vec::new();
    let picture = super::picture::Picture::new(w, 1, &mut known);
    (super::giving::goals(p, &picture).into_iter())
        .filter(|g| matches!(g.key, Key::GiveThing(..)))
        .collect()
}

#[test]
fn it_gives_an_ally_the_building_it_asks_for() {
    let (mut w, mut p) = asked_for_a_house(1000.0);
    assert_eq!(given_buildings(&p.thought(&w, 1)), []);
    ask_for(&mut w, Piece::Building(2));
    w.time += 1000.0;
    let orders = p.thought(&w, 1);
    assert_eq!(given_buildings(&orders), [2]);
    w.apply(1, Command::GiveBuilding { to: 3, building: 2 })
        .unwrap();
    // It's done with.
    assert!(thing_goals(&mut p, &w).is_empty());
}

#[test]
fn a_building_that_cant_be_given_yet_is_given_once_it_can() {
    let (mut w, mut p) = asked_for_a_house(1000.0);
    p.giving.watch(&w, 1);
    ask_for(&mut w, Piece::Building(2));
    w.buildings[2].besieged = Some(f32::INFINITY);
    assert_eq!(given_buildings(&p.thought(&w, 1)), []);
    w.buildings[2].besieged = None;
    w.time += 1000.0;
    assert_eq!(given_buildings(&p.thought(&w, 1)), [2]);
}

#[test]
fn it_keeps_a_building_from_an_ally_better_off() {
    let (mut w, mut p) = asked_for_a_house(0.0);
    w.set_stockpile(3, 1000.0);
    p.giving.watch(&w, 1);
    ask_for(&mut w, Piece::Building(2));
    assert_eq!(given_buildings(&p.thought(&w, 1)), []);
}

#[test]
fn a_building_asked_for_is_weighed_by_what_each_side_has() {
    let (mut w, mut p) = asked_for_a_house(300.0);
    w.set_stockpile(3, 50.0);
    p.giving.watch(&w, 1);
    ask_for(&mut w, Piece::Building(2));
    let priority = |p: &mut Planner, w: &World| thing_goals(p, w)[0].priority;
    // -100 + 300 - 50, with neither earning and no building counted.
    assert_eq!(priority(&mut p, &w), 150.0);
    w.rules.counted_buildings.insert(Id::from("house"));
    assert_eq!(priority(&mut p, &w), 180.0);
    // One still going up doesn't count, and theirs count against it.
    w.buildings[0].constructing = true;
    assert_eq!(priority(&mut p, &w), 170.0);
    w.buildings[1].owner = 3;
    assert_eq!(priority(&mut p, &w), 150.0);
}

#[test]
fn asking_again_changes_nothing_while_the_goal_lasts() {
    let (mut w, mut p) = asked_for_a_house(300.0);
    p.giving.watch(&w, 1);
    for piece in [2, 2, 1] {
        ask_for(&mut w, Piece::Building(piece));
        p.giving.watch(&w, 1);
    }
    assert_eq!(thing_goals(&mut p, &w).len(), 2);
    // It ends once the thing isn't its own, and asking makes another.
    w.buildings[2].owner = 2;
    assert_eq!(thing_goals(&mut p, &w).len(), 1);
    w.buildings[2].owner = 1;
    assert_eq!(thing_goals(&mut p, &w).len(), 1);
    ask_for(&mut w, Piece::Building(2));
    assert_eq!(thing_goals(&mut p, &w).len(), 2);
}

#[test]
fn a_building_asked_for_is_followed_as_it_packs_and_unpacks() {
    let (mut w, mut p) = asked_for_a_house(300.0);
    let r = testing::company(&mut w, 1);
    p.giving.watch(&w, 1);
    ask_for(&mut w, Piece::Building(1));
    p.giving.watch(&w, 1);
    let thing = |p: &mut Planner, w: &World| match thing_goals(p, w)[..] {
        [
            Goal {
                work: Work::GiveThing { piece, .. },
                ..
            },
        ] => piece,
        ref goals => panic!("{goals:?}"),
    };
    w.buildings[1].state = crate::State::Packed(0.0, r);
    assert_eq!(thing(&mut p, &w), Piece::Organization(r));
    w.organizations[r].unpacked_into = Some(2);
    assert_eq!(thing(&mut p, &w), Piece::Building(2));
}

#[test]
fn a_regiment_asked_for_is_never_given_but_tied_up() {
    let (mut w, mut p) = asked_for_a_house(1000.0);
    let r = testing::company(&mut w, 1);
    p.giving.watch(&w, 1);
    ask_for(&mut w, Piece::Organization(r));
    let orders = p.thought(&w, 1);
    assert_eq!(given_buildings(&orders), []);
    let key = Key::GiveThing(3, Piece::Organization(r));
    assert_eq!(p.serving_of(r), Some(&key));
}

#[test]
fn a_building_asked_for_is_packed_or_given_whichever_is_worth_more() {
    // One out of supply, asked for by an ally with no money.
    let orders = |mine: f32, packs_from: f32| {
        let mut w = depot_at([60.0, 60.0]);
        let depot = w.rules.packing.get_mut(&Id::from("depot")).unwrap();
        depot.health_min = packs_from;
        w.buildings[1].health = 0.5 * w.buildings[1].max_health();
        w.sides = testing::at_war();
        w.set_stockpile(1, mine);
        w.set_stockpile(3, 0.0);
        w.rules.tributable = ["house", "depot"].map(Id::from).into();
        for b in &mut w.buildings {
            b.fighter.targetable = true;
        }
        let mut p = planner(vec![gives()]);
        p.giving.watch(&w, 1);
        ask_for(&mut w, Piece::Building(1));
        p.thought(&w, 1)
    };
    // Packing it is worth 1000, and giving it what money it has over them.
    let few = orders(500.0, 0.0);
    assert_eq!(packs(&few), [&Command::Pack { building: 1 }]);
    assert_eq!(given_buildings(&few), []);
    let many = orders(5000.0, 0.0);
    assert_eq!(packs(&many), Vec::<&Command>::new());
    assert_eq!(given_buildings(&many), [1]);
    // One too damaged to pack is left for the ally.
    let damaged = orders(500.0, 0.9);
    assert_eq!(packs(&damaged), Vec::<&Command>::new());
    assert_eq!(given_buildings(&damaged), [1]);
}

// computer-players#bombarded-garrisons
#[test]
fn it_sends_militia_out_at_bombarders_its_garrison_outmatches() {
    use crate::denizens::tests::{HALL, MILL};
    use crate::militia::tests::{enemy, garrison};
    let sallies_when = |bombarded: bool, foe_worth: f32, on: bool, off: bool| {
        let mut w = garrison(4);
        if off {
            let id = w.buildings[HALL].id;
            w.triggers.computer.off_for_things.insert(id);
        }
        let foe = enemy(&mut w, 25.0);
        for (unit, worth) in [("guard", 50.0), ("pike", 50.0), ("soldier", foe_worth)] {
            rate(&mut w, unit, worth);
        }
        let foes = w.units[w.organizations[foe].units[0]].template.clone();
        rate(&mut w, foes.as_str(), foe_worth);
        if bombarded {
            w.buildings[MILL].bombarded.push(crate::Bombarder {
                by: Piece::Organization(foe),
                time: w.time,
                length: 5.0,
            });
        }
        w.buildings[HALL].airbase.sallies = on;
        let mut p = planner(vec![mood()]);
        p.refresh_strength(&w, 1);
        let mut orders = super::fighting::react(&mut p, &w, 1);
        orders.retain(|o| matches!(o, Command::Sally { .. }));
        orders
    };
    let sallies = |bombarded, foe_worth, on| sallies_when(bombarded, foe_worth, on, false);
    let turned = |on| vec![Command::Sally { building: HALL, on }];
    // Six denizens at 50 are worth 300.
    assert_eq!(sallies(true, 200.0, false), turned(true));
    assert_eq!(sallies(true, 200.0, true), []);
    assert_eq!(sallies(true, 400.0, false), []);
    assert_eq!(sallies(true, 400.0, true), turned(false));
    assert_eq!(sallies(false, 200.0, false), []);
    assert_eq!(sallies(false, 200.0, true), turned(false));
    // Not with computer control off for it (computer-players#thing-control-off).
    assert_eq!(sallies_when(true, 200.0, false, true), []);
}

/// [`crate::markers::tests::settlers`], whose builder builds centres on
/// the marker at [`MARKER`], in halves of the map.
fn settlers() -> World {
    let mut w = crate::markers::tests::settlers();
    halves(&mut w);
    w
}

use crate::markers::tests::AT as MARKER;

// computer-players#construct-goal, computer-players#required-object-ids
#[test]
fn it_founds_on_a_marker_it_has_explored_with_nothing_on_it() {
    let mut w = settlers();
    let founds = |w: &World| built_at(&planner(vec![likes_bunkers()]).thought(w, 1));
    assert_eq!(founds(&w), Some(MARKER));
    // A camp's on it.
    let mut held = w.clone();
    held.props[0].marker.as_mut().unwrap().under = Some(99);
    assert_eq!(founds(&held), None);
    // It has explored the region, but not the marker.
    w.set_fog(data::FogSetting::Full);
    w.explore_as_saved(&[(1, vec![false; w.explored(1).len()])].into());
    w.fog.explore(1, [20.0, 60.0], 3.0);
    assert_eq!(w.seen(1, MARKER), crate::Seen::Unexplored);
    assert_eq!(founds(&w), None);
    w.fog.explore(1, MARKER, 6.0);
    assert_eq!(founds(&w), Some(MARKER));
}

// computer-players#construct-flare-on-thing
#[test]
fn a_build_flare_on_a_place_adds_nothing_to_a_building_that_needs_a_marker() {
    let mut w = with_flares(settlers());
    let mut ego = likes_bunkers();
    ego.goal_engine.goal_priority.push(GoalPriority {
        goal_ids: Some(Id::from("CONSTRUCT")),
        minimum: 1000.0,
        ..Default::default()
    });
    let place = crate::FlareAim::Place(MARKER);
    w.apply(1, flare("team_build", None, place)).unwrap();
    let orders = planner(vec![ego.clone()]).thought(&w, 1);
    assert!(!builds(&orders), "{orders:?}");
    w.rules.zones = Default::default();
    let orders = planner(vec![ego]).thought(&w, 1);
    assert!(builds(&orders), "{orders:?}");
}

/// A mood holding 200 back for settlements in the first 100 seconds, until
/// it has 2.
fn reserving(mut ego: Ego) -> Ego {
    let r = &mut ego.goal_engine.resource_management;
    r.settlement_reserved_resources_amt = 200.0;
    r.settlement_reserved_resources_time = 100.0;
    r.settlement_reserved_resources_max_settlements = 2;
    ego
}

// computer-players#settlement-reserved-resources
#[test]
fn only_settling_spends_what_it_holds_back_for_settlements() {
    let mut w = settlers();
    w.set_stockpile(1, 250.0);
    let given = |w: &World, building: &str, cost| {
        let mut goal = building_goal(vec![0], None);
        goal.cost = cost;
        if let Work::Sent { order, .. } = &mut goal.work {
            *order = Command::Build {
                organization: 0,
                template: building.into(),
                at: MARKER,
                facing: [0.0, -1.0],
            };
        }
        // No house can go there, so what it holds says whether the goal was
        // carried out.
        let mut p = planner(vec![reserving(mood())]);
        let mut goals = vec![goal];
        p.weigh(w, &mut goals);
        chooses(&mut p, w, goals);
        p.carried_out(&Key::Construct(0))
    };
    assert!(given(&w, "bunker", 100.0));
    assert!(!given(&w, "house", 100.0));
    assert!(given(&w, "house", 50.0));
    // What costs nothing isn't held up.
    let mut poor = w.clone();
    poor.set_stockpile(1, 0.0);
    assert!(given(&poor, "house", 0.0));
    // Nor is anything late on, or with nowhere left to settle.
    let mut late = w.clone();
    late.time = 101.0;
    assert!(given(&late, "house", 100.0));
    let mut settled = w.clone();
    let centre = testing::building_of("bunker", 99, 2, MARKER);
    settled.add_buildings(&[centre]);
    settled.props[0].marker.as_mut().unwrap().under = Some(99);
    assert!(given(&settled, "house", 100.0));
    // A camp's site is still one to settle.
    settled.buildings.last_mut().unwrap().template = "camp".into();
    assert!(!given(&settled, "house", 100.0));
}

// computer-players#idle-for-money, computer-players#settlement-reserved-resources
#[test]
fn it_looks_for_no_building_while_the_last_it_chose_is_out_of_reach() {
    let mut w = settlers();
    let mut p = planner(vec![reserving(likes_bunkers())]);
    w.set_stockpile(1, 100.0);
    assert!(builds(&p.thought(&w, 1)));
    // Now it can't count on what's held back.
    w.time += 30.0;
    assert!(!builds(&p.thought(&w, 1)));
    w.set_stockpile(1, 300.0);
    w.time += 30.0;
    assert!(builds(&p.thought(&w, 1)));
}

/// [`village`], which can also recruit weak settlers who build centres,
/// with a free settlement marker.
fn settling_village() -> World {
    let mut w = village();
    rate(&mut w, "settler", 5.0);
    let mut settlers = w.rules.raisable[&Id::from("company_pikeman")].clone();
    settlers.template = Id::from("company_settler");
    for m in &mut settlers.members[..2] {
        m.template = Id::from("settler");
        let mut settler = testing::soldier(Vec::new());
        settler.builds = vec![Id::from("village")];
        m.fighter = Some(settler);
    }
    let rules = &mut w.rules;
    let id = || Id::from("company_settler");
    let takes = rules.economies[&Id::from("company_pikeman")].clone();
    rules.economies.insert(id(), takes);
    let logistics = rules.logistics[&Id::from("company_pikeman")];
    rules.logistics.insert(id(), logistics);
    rules.raisable.insert(id(), settlers);
    let list = rules.recruit_lists.get_mut(&Id::from("settlement"));
    list.unwrap().push(id());
    let centres = &mut rules.zones.centres;
    centres.insert("village".into(), "settlement".into());
    mark(&mut w, 900, [60.0, 60.0]);
    w
}

/// Covers the marker of [`settling_village`] with a building of `template`.
fn cover(w: &mut World, template: &str) {
    w.add_buildings(&[testing::building_of(template, 901, 2, [60.0, 60.0])]);
    w.props[0].marker.as_mut().unwrap().under = Some(901);
}

/// A mood that recruits only the settlers it asks for.
fn wants_settlers() -> Ego {
    let mut ego = mood();
    let recruiting = &mut ego.goal_engine.recruiting;
    recruiting.num_military_goals = 0;
    recruiting.specific_recruit_request.push(RecruitRequest {
        recruit_ids: Some(Id::from("company_settler")),
        base_priority: 1000.0,
        ..Default::default()
    });
    ego
}

fn recruits(orders: &[Command], company: &str) -> bool {
    (orders.iter()).any(|o| matches!(o, Command::Recruit { template, .. } if *template == company))
}

// computer-players#recruit-settlers
#[test]
fn it_recruits_settlers_until_every_site_is_settled() {
    let wanted = |w: &World, camped, settled| {
        let mut ego = wants_settlers();
        let recruiting = &mut ego.goal_engine.recruiting;
        recruiting.recruit_settlers_when_all_camped = camped;
        recruiting.recruit_settlers_when_all_settled = settled;
        recruits(&planner(vec![ego]).thought(w, 1), "company_settler")
    };
    let free = settling_village();
    assert!(wanted(&free, false, false));
    let mut camped = free.clone();
    cover(&mut camped, "camp");
    assert!(wanted(&camped, true, false));
    assert!(!wanted(&camped, false, false));
    let mut settled = free.clone();
    cover(&mut settled, "village");
    assert!(!wanted(&settled, true, false));
    assert!(wanted(&settled, true, true));
}

// computer-players#disbanding-for-settlers
#[test]
fn a_company_however_strong_makes_way_for_its_sides_first_settlers() {
    let mut w = settling_village();
    let pikemen = w.rules.raisable[&Id::from("company_pikeman")].clone();
    let settlers = w.rules.raisable[&Id::from("company_settler")].clone();
    w.add_organization(&pikemen);
    let mut second = w.clone();
    w.add_organization(&pikemen);
    let orders = planner(vec![wants_settlers()]).thought(&w, 1);
    assert!(orders.contains(&Command::Disband { organization: 0 }));
    assert!(recruits(&orders, "company_settler"), "{orders:?}");
    // It makes no room for more.
    second.add_organization(&settlers);
    let orders = planner(vec![wants_settlers()]).thought(&second, 1);
    assert!(!recruits(&orders, "company_settler"), "{orders:?}");
}

// computer-players#disbanding-for-settlers
#[test]
fn settlers_are_disbanded_only_once_every_site_is_settled() {
    let mut w = settling_village();
    let settlers = w.rules.raisable[&Id::from("company_settler")].clone();
    w.add_organization(&settlers);
    w.add_organization(&settlers);
    let disbands = |w: &World| {
        let orders = planner(vec![mood()]).thought(w, 1);
        (orders.iter()).any(|o| matches!(o, Command::Disband { .. }))
    };
    assert!(!disbands(&w));
    cover(&mut w, "camp");
    assert!(!disbands(&w));
    w.buildings.last_mut().unwrap().template = "village".into();
    assert!(disbands(&w));
}

/// A settlement template listing `items`, each worth 100 as the next, 50 as
/// a later one, and a tenth of those as a precursor.
fn template(id: &str, items: &[&str]) -> data::sai::SettlementTemplate {
    data::sai::SettlementTemplate {
        ids: Some(id.into()),
        priority: data::sai::TemplatePriority {
            priority: 1000.0,
            fuzziness: 0.0,
            ..Default::default()
        },
        build: (items.iter())
            .map(|&i| data::sai::BuildItem {
                ids: Some(i.into()),
                build_next_item_priority: 100.0,
                build_later_item_priority: 50.0,
                build_next_item_precursor_priority: 10.0,
                build_later_item_precursor_priority: 5.0,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
}

/// [`crate::structures::tests::building_town`] in halves of the map, whose
/// smithy upgrades into a forge.
fn town() -> World {
    let mut w = crate::structures::tests::building_town();
    let forms = ["smithy", "forge"].map(Id::from).to_vec();
    w.rules.zones.forms.insert("smithy".into(), forms);
    halves(&mut w);
    w
}

/// What `orders` have settlements put up.
fn structures(orders: &[Command]) -> Vec<&str> {
    (orders.iter())
        .filter_map(|o| match o {
            Command::BuildStructure { template, .. } => Some(template.as_str()),
            _ => None,
        })
        .collect()
}

// computer-players#structure-priority, computer-players#structure-goal-orders
#[test]
fn its_settlement_puts_up_what_its_template_lists_the_next_first() {
    let w = town();
    // The mill's had already, so the shrine is next.
    let built = |items: &[&str]| {
        let mut ego = mood();
        ego.settlement_templates = vec![template("plan", items)];
        let orders = planner(vec![ego]).thought(&w, 1);
        structures(&orders)
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(built(&["mill", "shrine", "smithy"]), ["shrine", "smithy"]);
    assert_eq!(built(&["mill", "smithy", "shrine"]), ["smithy", "shrine"]);
    // A smithy only leads to a forge.
    assert_eq!(built(&["forge", "shrine"]), ["shrine", "smithy"]);
    assert_eq!(built(&["mill"]), [""; 0]);
}

// computer-players#mixed-forces
#[test]
fn an_attack_on_any_of_a_settlement_with_places_for_walls_is_one_at_walls() {
    let walled = |w: &World, side: u32| {
        let p = &mut planner(vec![mood()]);
        let picture = super::picture::Picture::new(w, side, &mut Vec::new());
        let goals = super::fighting::goals(p, &picture);
        let attacks = goals.iter().filter_map(|g| match (&g.key, &g.work) {
            (Key::Attack(_), &Work::Force { walled, .. }) => Some(walled),
            _ => None,
        });
        attacks.collect::<Vec<_>>()
    };
    let mut w = town();
    w.sides = testing::at_war();
    let plan = w.rules.zones.plans.get_mut(&"settlement".into()).unwrap();
    let places = std::mem::take(&mut plan.places);
    let open = walled(&w, 2);
    assert!(!open.is_empty() && !open.contains(&true), "{open:?}");
    let plan = w.rules.zones.plans.get_mut(&"settlement".into()).unwrap();
    plan.places = places;
    assert!(!plan.places.is_empty());
    assert!(!walled(&w, 2).contains(&false));
}

// computer-players#repair-settlement-part
#[test]
fn a_settlement_sees_to_its_own_buildings_repairs() {
    let mut w = damaged_house(0.5);
    let house = w.buildings.len() - 1;
    let goals = |w: &World| {
        let mut p = planner(vec![repairs_houses()]);
        let picture = super::picture::Picture::new(w, 1, &mut Vec::new());
        let goals = super::keeping::goals(&mut p, &picture);
        let repair = goals.into_iter().find(|g| g.key == Key::Repair(house));
        let worth =
            super::choosing::worth_with(&p, &picture, vec![repair.clone().unwrap()], 0, &[]);
        (repair.unwrap().priority, worth)
    };
    let (priority, worth) = goals(&w);
    assert!(priority > 0.0 && worth == 0.0);
    let settlement = map::Settlement::new(
        1,
        "settlement".into(),
        1,
        w.buildings[house].id,
        &w.rules.zones,
    );
    w.settlements.push(settlement);
    assert_eq!(goals(&w), (priority, priority));
    assert!(repairs(&planner(vec![repairs_houses()]).thought(&w, 1)).is_empty());
}

// computer-players#structure-goal
#[test]
fn its_settlement_puts_up_nothing_it_cant_order_or_afford() {
    let mut ego = mood();
    likes(&mut ego, "shrine", 100.0);
    let built = |w: &World, ego: &Ego| {
        let orders = planner(vec![ego.clone()]).thought(w, 1);
        structures(&orders).len()
    };
    let w = town();
    assert_eq!(built(&w, &ego), 1);
    let mut besieged = w.clone();
    let hall = crate::denizens::tests::HALL;
    besieged.buildings[hall].besieged = Some(w.time);
    assert_eq!(built(&besieged, &ego), 0);
    // It can't use what's held back for settlements.
    let mut camped = w.clone();
    mark(&mut camped, 900, [20.0, 60.0]);
    camped.set_stockpile(1, 250.0);
    assert_eq!(built(&camped, &ego), 1);
    assert_eq!(built(&camped, &reserving(ego)), 0);
}

// computer-players#structure-goal-place
#[test]
fn each_look_for_a_place_moves_its_settlements_layout_on() {
    let mut w = town();
    let places = [[0.0, 10.0], [-10.0, 0.0], [0.0, -10.0]];
    let plan = w.rules.zones.plans.get_mut(&"settlement".into()).unwrap();
    plan.layouts = vec![data::StructureLayout {
        id: "ring".into(),
        places: places.to_vec(),
    }];
    let next = 0;
    let id = Id::from("ring");
    w.settlements[0].layout = Some(map::Layout { id, next });
    let mut ego = mood();
    likes(&mut ego, "shrine", 100.0);
    let mut p = planner(vec![ego]);
    let mut tried = Vec::new();
    for _ in 0..2 {
        let orders = p.thought(&w, 1);
        tried.extend(orders.iter().find_map(|o| match *o {
            Command::BuildStructure { at, .. } => at,
            _ => None,
        }));
        w.time += 30.0;
    }
    // The smithy, though it's worth nothing, has a place looked for too.
    assert_eq!(tried, [[30.0, 40.0], [40.0, 50.0]]);
}

/// The template each of `w`'s settlements of player 1's follows, once `p`
/// has given them out.
fn follows(p: &mut Planner, w: &World) -> Vec<Option<String>> {
    let picture = super::picture::Picture::new(w, 1, &mut Vec::new());
    super::structures::give_out(p, &picture);
    (w.settlements.iter())
        .map(|s| {
            let followed = p.structures.followed(s.id)?;
            Some(followed.ids.as_ref()?.to_string())
        })
        .collect()
}

fn some(id: &str) -> Option<String> {
    Some(id.to_owned())
}

// computer-players#settlement-template-qualifies, computer-players#settlement-template-score
#[test]
fn a_settlement_follows_the_template_nearest_what_it_has_that_it_can_build() {
    let w = town();
    let chosen = |templates: &[data::sai::SettlementTemplate]| {
        let mut ego = mood();
        ego.settlement_templates = templates.to_vec();
        follows(&mut planner(vec![ego]), &w).remove(0)
    };
    let (mills, shrines) = (
        template("mills", &["mill"]),
        template("shrines", &["shrine"]),
    );
    // By 20 either way for the mill it has, at 100.
    assert_eq!(chosen(&[shrines.clone(), mills.clone()]), some("mills"));
    let mut dear = shrines.clone();
    dear.priority.priority += 50.0;
    assert_eq!(chosen(&[dear, mills.clone()]), some("shrines"));
    // It has no market, but its smithy upgrades into a forge.
    assert_eq!(chosen(&[template("markets", &["mill", "market"])]), None);
    assert_eq!(chosen(&[template("forges", &["forge"])]), some("forges"));
    let mut worthless = mills;
    worthless.priority.priority = -20.0;
    assert_eq!(chosen(&[worthless]), None);
}

/// [`town`] with a second settlement like its first, but with no mill.
fn towns() -> World {
    let mut w = town();
    w.add_buildings(&[testing::building_of("hall", 70, 1, [40.0, 10.0])]);
    let mut second = w.settlements[0].clone();
    (second.id, second.centre) = (61, 70);
    second.structures.clear();
    w.settlements.push(second);
    w
}

// computer-players#settlement-template-choice
#[test]
fn a_template_goes_to_no_more_settlements_than_it_may() {
    let w = towns();
    let mut ego = mood();
    let mut one = template("one", &["mill"]);
    one.filters.instances_max = 1.0;
    let mut other = template("other", &["mill"]);
    other.priority.priority = 500.0;
    ego.settlement_templates = vec![one, other];
    // The one with the mill scores the more for both.
    let given = follows(&mut planner(vec![ego.clone()]), &w);
    assert_eq!(given, [some("one"), some("other")]);
    ego.settlement_templates.pop();
    let given = follows(&mut planner(vec![ego.clone()]), &w);
    assert_eq!(given, [some("one"), None]);
    // A penalty for each it's gone to rules it out as well.
    let template = &mut ego.settlement_templates[0];
    template.filters.instances_max = 10.0;
    template.priority.repeat_penalty = 1000.0;
    let given = follows(&mut planner(vec![ego]), &w);
    assert_eq!(given, [some("one"), None]);
}

// computer-players#settlement-template-score, computer-players#settlement-next-template
#[test]
fn a_settlement_keeps_its_template_by_inertia_until_its_done() {
    let w = town();
    let after = |first: data::sai::SettlementTemplate, extra: f32| {
        let mut ego = mood();
        let mut second = template("second", &["mill"]);
        second.priority.priority = 0.0;
        ego.settlement_templates = vec![first, second];
        let mut p = planner(vec![ego.clone()]);
        assert_eq!(follows(&mut p, &w), [some("first")]);
        ego.settlement_templates[1].priority.priority = 1000.0 + extra;
        p.set_moods(vec![ego]);
        follows(&mut p, &w).remove(0)
    };
    let first = template("first", &["mill", "shrine"]);
    assert_eq!(after(first.clone(), 200.0), some("first"));
    assert_eq!(after(first.clone(), 300.0), some("second"));
    // The next has the inertia only once it has all the first lists.
    let linked = |items: &[&str]| {
        let mut first = template("first", items);
        first.links.next_template = Some("second".into());
        first
    };
    assert_eq!(after(linked(&["mill", "shrine"]), 0.0), some("first"));
    assert_eq!(after(linked(&["mill"]), 0.0), some("second"));
}

// computer-players#saving-for-goal, computer-players#settlement-reserved-resources
#[test]
fn a_goal_the_reserve_puts_out_of_reach_is_passed_over() {
    let mut w = settlers();
    w.set_stockpile(1, 310.0);
    let research = Goal {
        key: Key::Research("radar".into()),
        priority: 500.0,
        cost: 60.0,
        work: Work::Orders(vec![Command::Stop { organization: 0 }]),
    };
    // Building is settled last but comes out worth the most, by its
    // builder.
    let mut settle = building_goal(vec![0], None);
    settle.cost = 100.0;
    settle.priority = 10.0;
    if let Work::Sent { order, .. } = &mut settle.work {
        *order = Command::Build {
            organization: 0,
            template: "bunker".into(),
            at: MARKER,
            facing: [0.0, -1.0],
        };
    }
    let mut ego = reserving(mood());
    ego.goal_engine.goal_priority.push(GoalPriority {
        goal_ids: Some(Id::from("CONSTRUCT")),
        actor_preference: vec![ActorPreference {
            actor_ids: Some(w.organizations[0].template.clone()),
            value: 5000.0,
            ..Default::default()
        }],
        ..Default::default()
    });
    let mut p = planner(vec![ego]);
    let mut goals = vec![research, settle];
    p.weigh(&w, &mut goals);
    let orders = chooses(&mut p, &w, goals);
    // It's carried out, but not paid for, nor saved for.
    assert!(p.carried_out(&Key::Research("radar".into())));
    assert!(!orders.contains(&Command::Stop { organization: 0 }));
    assert!(builds(&orders), "{orders:?}");
}

/// What `ego` makes of `one` for player 1, scaled as it stands.
fn worth_of(ego: &Ego, w: &World, one: super::liking::One) -> f32 {
    let picture = super::picture::Picture::new(w, 1, &mut Vec::new());
    let parts = super::liking::Parts::ECONOMIC;
    super::liking::worth(ego, &picture, 1, parts, &[one])
}

// computer-players#component-values
#[test]
fn things_count_for_the_components_they_have() {
    let mut w = town();
    let has = |c: &str| std::iter::once(Id::from(c)).collect();
    w.rules.components.insert("mill".into(), has("Denizen"));
    w.rules.components.insert("shrine".into(), has("Builder"));
    let mut ego = mood();
    ego.goal_engine.actor_value.scaling_mult = 1.0;
    let worth = |ego: &Ego, template: &str, stands: bool| {
        let id = Id::from(template);
        let one = super::liking::to_build(&w, &id, None);
        worth_of(
            ego,
            &w,
            super::liking::One {
                standing: stands,
                settlement: one.settlement && !stands,
                ..one
            },
        )
    };
    let plain = ego.clone();
    let value = |component: &str, value, new_construction_only| data::sai::ComponentValue {
        component_ids: Some(component.into()),
        value,
        new_construction_only,
    };
    ego.goal_engine.actor_value.component_value = vec![
        value("SETTLEMENT", 200.0, false),
        value("BUILDER", 40.0, false),
        value("DENIZEN", 100.0, true),
    ];
    let gain = |t: &str, stands| worth(&ego, t, stands) - worth(&plain, t, stands);
    assert_eq!([gain("hall", false), gain("hall", true)], [200.0, 0.0]);
    assert_eq!([gain("mill", false), gain("mill", true)], [100.0, 0.0]);
    assert_eq!([gain("shrine", false), gain("shrine", true)], [40.0, 40.0]);
}

// computer-players#wall-strength
#[test]
fn an_attack_on_a_settlement_wants_more_by_its_level_and_how_whole_it_is() {
    let hall = crate::denizens::tests::HALL;
    let wants = |w: &World, value: f32| {
        let mut ego = mood();
        let strength = &mut ego.goal_engine.combat.wall_strength;
        strength.settlement_level = vec![data::sai::LevelStrength { level: 0, value }];
        ego.goal_engine.offensive_cv.min_cv_to_assign = 0.0;
        let p = &mut planner(vec![ego]);
        let picture = super::picture::Picture::new(w, 2, &mut Vec::new());
        let goals = super::fighting::goals(p, &picture);
        goals.iter().find_map(|g| match (&g.key, &g.work) {
            (Key::Attack(_), Work::Force { strength, .. }) => Some(strength.target),
            _ => None,
        })
    };
    let mut w = town();
    w.sides = testing::at_war();
    w.rules.airfields.clear();
    let added = |w: &World| wants(w, 60.0).unwrap() - wants(w, 0.0).unwrap();
    // It has no combat value to be a share of.
    assert_eq!(added(&w), 0.0);
    rate(&mut w, "hall", 50.0);
    assert!((added(&w) - 60.0).abs() < 0.01, "{}", added(&w));
    w.buildings[hall].health = w.buildings[hall].max_health() / 2.0;
    assert!((added(&w) - 30.0).abs() < 0.01, "{}", added(&w));
}

// computer-players#economic-excess
#[test]
fn plenty_of_every_resource_left_over_adds_a_bonus_for_each() {
    let kinds = ["stone", "wood", "iron", "mana", "unit_limit_provided"];
    let mut w = town();
    let kept = w.rules.economy.resources[0].clone();
    w.rules.economy.resources = (kinds.iter())
        .map(|&k| data::ResourceKind {
            id: k.into(),
            role: data::ResourceRole::Upkeep,
            ..kept.clone()
        })
        .collect();
    let mut ego = mood();
    ego.goal_engine.economic_excess = [(5.0, 10.0), (10.0, 20.0), (15.0, 50.0)]
        .map(|(quantity, bonus)| data::sai::EconomicExcess { quantity, bonus })
        .to_vec();
    let bonus = |wood: f32, uses: f32| {
        let mut picture = super::picture::Picture::new(&w, 1, &mut Vec::new());
        for (kind, amount) in kinds.iter().zip([12.0, wood, 20.0, 5.0, 40.0]) {
            picture.balance.net.set(kind, amount);
        }
        super::liking::excess(&ego, &picture, &testing::amounts(&[("wood", uses)]))
    };
    assert_eq!(bonus(6.0, 0.0), 140.0);
    assert_eq!(bonus(4.0, 0.0), 0.0);
    // Less what it uses itself.
    assert_eq!(bonus(6.0, 2.0), 0.0);
    assert_eq!(bonus(12.0, 2.0), 150.0);
}

// computer-players#kohan-ii-differences
#[test]
fn early_on_it_attacks_only_camps_while_they_hold_the_last_sites() {
    let mut w = town();
    w.sides = testing::at_war();
    w.add_buildings(&[testing::building_of("den", 90, 1, [20.0, 60.0])]);
    let den = w.buildings.len() - 1;
    mark(&mut w, 900, [20.0, 60.0]);
    w.props.last_mut().unwrap().marker.as_mut().unwrap().under = Some(90);
    let hall = crate::denizens::tests::HALL;
    let mut ego = mood();
    ego.goal_engine.combat.attack_camps_only_priority_multiplier = 0.25;
    let of = |w: &World, ego: &Ego, b| {
        let picture = super::picture::Picture::new(w, 2, &mut Vec::new());
        super::fighting::camps_first(ego, &picture, crate::Piece::Building(b))
    };
    assert_eq!([of(&w, &ego, hall), of(&w, &ego, den)], [0.25, 1.0]);
    let mut later = w.clone();
    later.time = 901.0;
    assert_eq!(of(&later, &ego, hall), 1.0);
    // Nor while a site's free.
    let mut free = w.clone();
    mark(&mut free, 901, [60.0, 60.0]);
    assert_eq!(of(&free, &ego, hall), 1.0);
    ego.goal_engine
        .combat
        .attack_camps_only_until_num_settlements = 0;
    assert_eq!(of(&w, &ego, hall), 1.0);
}

/// [`crate::upgrades::tests::full`] in halves of the map.
fn full_town() -> World {
    let mut w = crate::upgrades::tests::full();
    let forms = [
        ("hall", &["hall", "castle"][..]),
        ("mill", &["mill", "foundry", "press"]),
    ];
    for (from, into) in forms {
        let into = into.iter().map(|&i| Id::from(i)).collect();
        w.rules.zones.forms.insert(from.into(), into);
    }
    halves(&mut w);
    w
}

/// Its upgrade goals in `w` with `ego`, each with its priority.
fn upgrades(w: &World, ego: &Ego) -> Vec<(usize, String, f32)> {
    let p = &mut planner(vec![ego.clone()]);
    let picture = super::picture::Picture::new(w, 1, &mut Vec::new());
    super::structures::give_out(p, &picture);
    (super::upgrading::goals(p, &picture).into_iter())
        .filter_map(|g| match g.key {
            Key::Upgrade(b, template) => Some((b, template.to_string(), g.priority)),
            _ => None,
        })
        .collect()
}

// computer-players#upgrade-goal, computer-players#upgrade-priority
#[test]
fn it_upgrades_a_building_for_what_that_gains_over_it_as_it_is() {
    use crate::denizens::tests::{HALL, MILL};
    let w = full_town();
    let mut ego = mood();
    assert_eq!(upgrades(&w, &ego), []);
    likes(&mut ego, "foundry", 100.0);
    likes(&mut ego, "castle", 30.0);
    let gained = [(HALL, "castle", 30.0), (MILL, "foundry", 100.0)];
    let gained = gained.map(|(b, t, p)| (b, t.to_owned(), p));
    let mut found = upgrades(&w, &ego);
    found.sort_by_key(|&(b, ..)| b != HALL);
    assert_eq!(found, gained);
    let orders = planner(vec![ego.clone()]).thought(&w, 1);
    let order = |b, t: &str| crate::upgrades::tests::upgrade(b, t);
    assert!(orders.contains(&order(MILL, "foundry")), "{orders:?}");
    assert!(orders.contains(&order(HALL, "castle")), "{orders:?}");
    // What it likes about the mill is lost with it.
    likes(&mut ego, "mill", 60.0);
    assert!(upgrades(&w, &ego).contains(&(MILL, "foundry".into(), 40.0)));
    // Not one it couldn't order, or save up for.
    let mut barred = w.clone();
    barred.sides.players[0].barred.push("foundry".into());
    assert!(upgrades(&barred, &ego).iter().all(|(b, ..)| *b == HALL));
    let mut poor = w.clone();
    poor.set_stockpile(1, 0.0);
    assert_eq!(upgrades(&poor, &ego), []);
}

// computer-players#upgrade-priority
#[test]
fn its_settlements_template_adds_to_an_upgrade_as_to_a_structure() {
    let w = full_town();
    let mut ego = mood();
    ego.settlement_templates = vec![template("plan", &["foundry", "press"])];
    let priorities: Vec<f32> = upgrades(&w, &ego).into_iter().map(|u| u.2).collect();
    assert_eq!(priorities, [100.0, 50.0]);
}

/// A mood whose one settlement template lists a smithy, making room for
/// which is worth `upgrade` and `clear`.
fn makes_room(upgrade: f32, clear: f32) -> Ego {
    let mut ego = mood();
    let mut plan = template("plan", &["shrine", "smithy"]);
    plan.build[1].upgrade_settlement_priority = upgrade;
    plan.build[1].destroy_mismatch_priority = clear;
    ego.settlement_templates = vec![plan];
    ego.goal_engine.destroy.base_priority = 0.0;
    ego.goal_engine.destroy.fuzzy_factor = 0.0;
    ego
}

// computer-players#settlement-needs-room
#[test]
fn a_full_settlement_makes_room_for_what_its_template_lacks() {
    use crate::denizens::tests::{HALL, MILL};
    let w = full_town();
    let clears = |w: &World, ego: &Ego| {
        let p = &mut planner(vec![ego.clone()]);
        let picture = super::picture::Picture::new(w, 1, &mut Vec::new());
        super::structures::give_out(p, &picture);
        (0..w.buildings.len())
            .filter(|&b| p.structures.clearing(w, b) > 0.0)
            .collect::<Vec<_>>()
    };
    let ego = makes_room(70.0, 40.0);
    assert_eq!(upgrades(&w, &ego), [(HALL, "castle".into(), 70.0)]);
    // The shrine's listed.
    let cleared = clears(&w, &ego);
    assert!(!cleared.contains(&HALL) && cleared.contains(&MILL));
    assert!(!cleared.contains(&(w.buildings.len() - 1)));
    // Nothing's cleared while the centre's on its way to making room.
    let mut under_way = w.clone();
    let order = crate::upgrades::tests::upgrade(HALL, "castle");
    under_way.apply(1, order).unwrap();
    assert_eq!(clears(&under_way, &ego), [0usize; 0]);
    // With a place free it needs none, nor if something becomes it.
    let mut free = w.clone();
    free.settlements[0].structures.pop();
    assert_eq!(clears(&free, &ego), [0usize; 0]);
    let mut leads = w.clone();
    let into = vec!["mill".into(), "smithy".into()];
    leads.rules.zones.forms.insert("mill".into(), into);
    assert_eq!(clears(&leads, &ego), [0usize; 0]);
}

// computer-players#room-made-once
#[test]
fn only_one_thing_makes_room_a_think() {
    use crate::denizens::tests::{HALL, MILL};
    let w = full_town();
    let given = |ego: &Ego| {
        let mut orders = planner(vec![ego.clone()]).thought(&w, 1);
        orders.retain(|o| matches!(o, Command::Upgrade { .. } | Command::Sell { .. }));
        orders
    };
    let castle = crate::upgrades::tests::upgrade(HALL, "castle");
    let mut ego = makes_room(70.0, 40.0);
    assert_eq!(given(&ego), std::slice::from_ref(&castle));
    // One worth giving anyway still is.
    likes(&mut ego, "foundry", 10.0);
    let foundry = crate::upgrades::tests::upgrade(MILL, "foundry");
    assert_eq!(given(&ego), [castle, foundry]);
}

/// [`crate::companies::tests::drawing_board`], its pikemen and dragoons
/// rated, in halves of the map.
fn drawing_board() -> World {
    let mut w = crate::companies::tests::drawing_board();
    for unit in ["pikeman", "dragoon"] {
        rate(&mut w, unit, 50.0);
    }
    halves(&mut w);
    w
}

/// Has `ego`'s `unit` like having `other` in its company by `priority`.
fn prefers(ego: &mut Ego, unit: &str, other: &str, priority: f32) {
    let recruiting = &mut ego.goal_engine.recruiting;
    (recruiting.recruit_preference).push(data::sai::RecruitPreference {
        unit_ids: Some(unit.into()),
        r#match: vec![data::sai::PreferredUnit {
            unit_ids: Some(other.into()),
            priority,
        }],
    });
}

/// The unit in each slot of the company it recruits, its hero apart.
fn drawn_up(w: &World, ego: &Ego) -> Option<(Vec<String>, Option<String>)> {
    let orders = planner(vec![ego.clone()]).thought(w, 1);
    orders.into_iter().find_map(|o| match o {
        Command::Recruit { design, hero, .. } => {
            let name = |u: Option<Id>| u.map_or(String::new(), |u| u.to_string());
            let units = design.unwrap().into_iter().map(name).collect();
            Some((units, hero.map(|h| h.to_string())))
        }
        _ => None,
    })
}

// computer-players#recruit-empty-slots, computer-players#recruit-preference
#[test]
fn it_fills_a_companys_slots_with_what_suits_the_rest_best() {
    let w = drawing_board();
    let mut ego = mood();
    likes(&mut ego, "banneret", 20.0);
    let units = |ego: &Ego| drawn_up(&w, ego).map(|(units, _)| units.join(" "));
    assert_eq!(units(&ego).unwrap(), "pikeman dragoon banneret");
    // The captain gives way to one the rest like more.
    let mut captains = ego.clone();
    prefers(&mut captains, "dragoon", "captain", 30.0);
    assert_eq!(units(&captains).unwrap(), "pikeman dragoon captain");
    // One's own entries for the others count for nothing.
    let mut own = ego.clone();
    prefers(&mut own, "captain", "dragoon", 30.0);
    assert_eq!(units(&own).unwrap(), "pikeman dragoon banneret");
    // A slot can be left empty but where that's ruled out or one's needed.
    let mut alone = ego.clone();
    prefers(&mut alone, "pikeman", "dragoon", -1000.0);
    assert_eq!(units(&alone).unwrap(), "pikeman  banneret");
    alone.goal_engine.recruiting.empty_slot_value = -1.0;
    assert_eq!(units(&alone), None);
    let mut leaderless = ego;
    for captain in ["captain", "banneret"] {
        prefers(&mut leaderless, "pikeman", captain, -1000.0);
    }
    assert_eq!(units(&leaderless), None);
}

// computer-players#recruit-empty-slots
#[test]
fn it_recruits_a_company_with_a_hero_to_lead_it() {
    let mut w = drawing_board();
    let andyr = Id::from("andyr");
    let mut alone = w.rules.raisable[&Id::from("captain")].clone();
    alone.template = andyr.clone();
    alone.members[0].template = andyr.clone();
    w.rules.raisable.insert(andyr.clone(), alone);
    let kind = w.rules.kinds[&Id::from("captain")].clone();
    w.rules.kinds.insert(andyr.clone(), kind);
    w.rules.heroes = vec![data::Hero {
        id: andyr.clone(),
        random: true,
        group: None,
    }];
    w.gain_hero(1, &andyr);
    let mut ego = mood();
    likes(&mut ego, "andyr", 50.0);
    likes(&mut ego, "captain", 20.0);
    let (units, hero) = drawn_up(&w, &ego).unwrap();
    assert_eq!((units[2].as_str(), hero.as_deref()), ("", Some("andyr")));
    for order in planner(vec![ego]).thought(&w, 1) {
        w.apply(1, order).unwrap();
    }
    assert_eq!(w.led_by(0).unwrap().hero, andyr);
}

/// [`crate::heroes::tests::led`] in halves of the map, its pikemen rated,
/// with `n` companies in supply, each with all its members.
fn companies_for_heroes(n: usize) -> World {
    let mut w = crate::heroes::tests::led();
    rate(&mut w, "pikeman", 50.0);
    halves(&mut w);
    let company = w.rules.raisable[&Id::from("company_pikeman")].clone();
    for _ in 0..n {
        let r = w.add_organization(&company);
        w.organizations[r].in_supply = true;
    }
    w
}

/// The one hero order `ego` gives in `w`, as the hero and its company.
fn hero_given(w: &World, ego: &Ego) -> Option<(String, usize)> {
    let orders = planner(vec![ego.clone()]).thought(w, 1);
    let mut given = orders.into_iter().filter_map(|o| match o {
        Command::AttachHero { organization, hero } => Some((hero.to_string(), organization)),
        _ => None,
    });
    let first = given.next();
    assert_eq!(given.next(), None);
    first
}

fn designed(w: &mut World, r: usize, flank: &str) {
    let units = ["pikeman", flank, "captain"].map(|u| Some(Id::from(u)));
    w.organizations[r].design = Some(units.to_vec());
}

// computer-players#hero-goals, computer-players#hero-choice
#[test]
fn a_hero_is_given_the_company_that_suits_them_best() {
    let andyr = |r| Some(("andyr".to_owned(), r));
    let mut w = companies_for_heroes(2);
    designed(&mut w, 0, "dragoon");
    designed(&mut w, 1, "archer");
    let mut ego = mood();
    prefers(&mut ego, "archer", "andyr", 25.0);
    assert_eq!(hero_given(&w, &ego), andyr(1));
    // They wait for a company much better than those that can take them.
    let strength = super::economy::full_strength(&w, 0) * 2.0;
    w.organizations[1].in_supply = false;
    assert_eq!(hero_given(&w, &ego), andyr(0));
    ego.goal_engine.heroes.wait_for_out_of_supply_mult = 0.9;
    assert_eq!(hero_given(&w, &ego), None);
    // Leading one, they leave it only for one enough better.
    w.organizations[1].in_supply = true;
    w.apply(
        1,
        Command::AttachHero {
            organization: 0,
            hero: "andyr".into(),
        },
    )
    .unwrap();
    ego.goal_engine.heroes.move_hero_mult = 1.0 + 20.0 / strength;
    assert_eq!(hero_given(&w, &ego), andyr(1));
    ego.goal_engine.heroes.move_hero_mult = 1.0 + 30.0 / strength;
    assert_eq!(hero_given(&w, &ego), None);
}

// computer-players#one-hero-a-think
#[test]
fn a_second_hero_takes_over_only_with_a_company_that_scores_more() {
    let mut w = companies_for_heroes(2);
    let arossa = Id::from("arossa");
    let mut alone = w.rules.raisable[&Id::from("andyr")].clone();
    alone.template = arossa.clone();
    alone.members[0].template = arossa.clone();
    w.rules.raisable.insert(arossa.clone(), alone);
    w.rules.heroes.push(data::Hero {
        id: arossa.clone(),
        random: true,
        group: None,
    });
    w.gain_hero(1, &arossa);
    let ego = mood();
    assert_eq!(hero_given(&w, &ego).unwrap().0, "andyr");
    designed(&mut w, 1, "archer");
    let mut liked = ego;
    prefers(&mut liked, "archer", "arossa", 25.0);
    assert_eq!(hero_given(&w, &liked), Some(("arossa".into(), 1)));
}

// computer-players#settlement-counted-whole
#[test]
fn a_settlement_is_one_thing_to_attack_and_defend_worth_all_its_parts() {
    use crate::denizens::tests::{HALL, MILL};
    let mut w = town();
    w.sides = testing::at_war();
    let hall = w.buildings[HALL].position;
    let mut ego = mood();
    ego.goal_engine.actor_value.scaling_mult = 1.0;
    ego.goal_engine.actor_value.component_value = vec![data::sai::ComponentValue {
        component_ids: Some("SETTLEMENT".into()),
        value: 200.0,
        new_construction_only: false,
    }];
    let worths = |ego: &Ego| {
        let picture = super::picture::Picture::new(&w, 2, &mut Vec::new());
        let of = |b| super::fighting::target_worth(ego, &picture, crate::Piece::Building(b));
        let far = super::liking::distance_factor(ego, &w, picture.side_centre, hall);
        (of(HALL), of(MILL), far)
    };
    let (whole, mill, far) = worths(&ego);
    // What liking its parts adds is no part of it.
    likes(&mut ego, "hall", 1000.0);
    likes(&mut ego, "mill", 500.0);
    assert_eq!(worths(&ego).0, whole);
    assert!(whole >= 200.0 * far, "{whole} {mill}");
    likes(&mut ego, "settlement", 30.0);
    assert!((worths(&ego).0 - whole - 30.0).abs() < 0.01);
    // Though it likes the mill more, the settlement's what it goes for.
    let targets = |player: u32, defends: bool| {
        let p = &mut planner(vec![ego.clone()]);
        let picture = super::picture::Picture::new(&w, player, &mut Vec::new());
        (super::fighting::goals(p, &picture).into_iter())
            .filter_map(|g| match (g.key, g.work) {
                (Key::Attack(_), Work::Force { approach, .. }) if !defends => Some(approach),
                (Key::Defend(_), Work::Force { approach, .. }) if defends => Some(approach),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let centre = crate::Piece::Building(HALL);
    use super::planner::Approach;
    assert_eq!(targets(2, false), [Approach::Onto(centre)]);
    assert_eq!(targets(1, true), [Approach::GuardPiece(centre)]);
}

// computer-players#destroy-goal
#[test]
fn it_never_razes_a_settlements_centre() {
    use crate::denizens::tests::HALL;
    let mut w = full_town();
    for sold in ["hall", "mill"] {
        w.rules.sellable.insert(sold.into());
    }
    let mut ego = mood();
    ego.goal_engine.destroy.base_priority = 1000.0;
    let orders = planner(vec![ego]).thought(&w, 1);
    let sells = |b| orders.contains(&Command::Sell { building: b });
    assert!((0..w.buildings.len()).any(sells), "{orders:?}");
    assert!(!sells(HALL), "{orders:?}");
}

/// Checks that the company on its way in `w`, which `appeared` finds once
/// it's there, counts from when it appears, by those of it out so far.
fn counts_as_it_comes(mut w: World, appeared: impl Fn(&World) -> Option<usize>) {
    use super::picture::Picture;
    halves(&mut w);
    rate(&mut w, "soldier", 50.0);
    let strength = |w: &World, player| {
        let picture = Picture::new(w, player, &mut Vec::new());
        (0..2).map(|g| picture.strength_of(1, g)).sum::<f32>()
    };
    let before = [1, 2].map(|p| strength(&w, p));
    testing::run_until(&mut w, 60.0, |w| appeared(w).is_some());
    let r = appeared(&w).unwrap();
    assert!(w.organizations[r].arriving);
    assert_eq!(w.survivors(r).count(), 1);
    // Its own computer player may give it goals.
    let own = Picture::new(&w, 1, &mut Vec::new());
    assert!(own.organizations.contains(&r));
    // An enemy's has it as a target.
    let enemy = Picture::new(&w, 2, &mut Vec::new());
    assert!((enemy.known.iter()).any(|k| k.piece == Piece::Organization(r)));
    let first = [1, 2].map(|p| strength(&w, p));
    assert!(first[0] > before[0] && first[1] > before[1]);
    // The rest add theirs as they come out.
    testing::run_until(&mut w, 60.0, |w| w.survivors(r).count() == 3);
    assert!(w.organizations[r].arriving);
    let all = [1, 2].map(|p| strength(&w, p));
    assert!(all[0] > first[0] && all[1] > first[1]);
}

#[test]
fn a_regiment_dropped_counts_from_when_its_first_is_let_go() {
    // `computer-players#counted-as-wholes`
    let mut w = crate::delivery::tests::airfield();
    let drop = Command::Deliver {
        building: 0,
        template: Id::from("company"),
        to: [40.0, 20.0],
    };
    w.apply(1, drop).unwrap();
    counts_as_it_comes(w, |w| w.deliveries.first()?.organization());
}

#[test]
fn a_regiment_shipped_in_counts_from_when_its_first_is_ashore() {
    // `computer-players#counted-as-wholes`
    let mut w = crate::sealift::tests::coast();
    let company = Id::from("company");
    assert!(w.sail_in_named(1, &company, [70.0, 40.0], [30.0, 40.0], ""));
    counts_as_it_comes(w, |w| w.boats.first()?.organization());
}
