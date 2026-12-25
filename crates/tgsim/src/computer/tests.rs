use std::sync::Arc;

use tgdata::sai::{
    ActorPreference, ActorPriority, Ego, Filter, GoalPriority, Profile, RecruitRequest,
    TechPriority,
};
use tgdata::{Id, Statistic};
use tgmap::{Region, Regions};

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
fn mood() -> Ego {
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

fn planner(moods: Vec<Ego>) -> Planner {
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
        actor_preference: vec![tgdata::sai::ActorPreference {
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
    let mut ego = mood();
    ego.goal_engine.general_settings.reaction_time = 1.0;
    ego.reactive_ai.reaction_time = 0.5;
    let seldom = Profile {
        strength_refresh: 3600.0,
        ..profile(vec![ego])
    };
    Planner::new(Arc::new(seldom), 1, 0.0)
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

#[test]
fn early_on_new_ground_seen_brings_a_plan_the_gap_after() {
    let mut w = base();
    w.set_fog(tgdata::FogSetting::Full);
    let mut turns = Turns::default();
    let mut p = waiting_planner();
    assert!(plans_after(&mut p, &mut w, &mut turns, 0.0));
    assert!(!plans_after(&mut p, &mut w, &mut turns, 5.0));
    let mut tiles = w.explored(1);
    let unseen = tiles.iter().position(|&e| !e).unwrap();
    tiles[unseen] = true;
    w.explore_as_saved(&[(1, tiles)].into());
    assert!(!plans_after(&mut p, &mut w, &mut turns, crate::TICK));
    assert!(plans_after(&mut p, &mut w, &mut turns, 2.0));
}

#[test]
fn late_or_with_more_settlements_a_finished_building_waits_for_its_plan() {
    let finishing = |w: &mut World, time: f32| {
        let mut turns = Turns::default();
        let mut p = waiting_planner();
        w.time = time;
        let b = (w.buildings.iter()).position(|b| b.owner == 1).unwrap();
        w.buildings[b].constructing = true;
        assert!(plans_after(&mut p, w, &mut turns, 0.0));
        w.buildings[b].constructing = false;
        assert!(!plans_after(&mut p, w, &mut turns, crate::TICK));
        plans_after(&mut p, w, &mut turns, 5.0)
    };
    assert!(finishing(&mut base(), 0.0));
    // At the time the profile gives, it's too late.
    assert!(!finishing(&mut base(), 600.0));
    let mut w = base();
    let centre = (w.buildings.iter()).find(|b| b.owner == 1).unwrap().id;
    for id in 0..3 {
        w.settlements.push(tgmap::Settlement {
            id,
            template: Id::from("settlement"),
            owner: 1,
            centre,
        });
    }
    assert!(!finishing(&mut w, 0.0));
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

#[test]
fn it_counts_on_losing_money_while_its_income_is_negative() {
    let mut w = base();
    // Just what a truck costs.
    w.set_stockpile(1, 250.0);
    let mut ego = mood();
    asks_for(&mut ego, "oil", 250.0);
    assert_eq!(planner(vec![ego.clone()]).thought(&w, 1).len(), 1);
    // Short of ammo, the HQ buys it for more money than it earns.
    let house = w.rules.economies.get_mut(&Id::from("house")).unwrap();
    house.upkeep.set("ammo", 40.0);
    assert!(planner(vec![ego.clone()]).thought(&w, 1).is_empty());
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
fn a_favourite_in_a_mood_filter_stands_at_minus_one() {
    let w = base();
    let favourite = |min: f32, max: f32| Filter {
        stat: Some(Id::from("FAVORITE_UNIT")),
        min,
        max,
        statistic: Some(Statistic::Favorite),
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

#[test]
fn its_trucks_on_their_way_are_sent_again_only_to_another_region() {
    let mut w = base();
    let t = testing::numbered_truck(&mut w, 40, 1, [20.0, 40.0]);
    let mut enemy = testing::raised_company(&mut w, 2);
    enemy.id = 50;
    enemy.place([60.0, 40.0], [0.0, 1.0]);
    w.add_organization(&enemy);
    rate(&mut w, "soldier", 50.0);
    let mut ego = mood();
    ego.goal_engine.unpacking.num_random_regions = 0;
    let unpacks = |w: &World| {
        let mut p = planner(vec![ego.clone()]);
        let orders = p.thought(w, 1);
        assert_eq!(p.served(Member::Organization(t)), Some(&Key::Unpack(t)));
        (orders.iter()).any(|o| matches!(o, Command::Unpack { .. }))
    };
    // Already headed for the left half, which still wins, it keeps going.
    w.organizations[t].task.unpack_at = Some(([22.0, 40.0], [0.0, 1.0]));
    assert!(!unpacks(&w));
    // Headed into the enemy's half, it's turned back.
    w.organizations[t].task.unpack_at = Some(([60.0, 40.0], [0.0, 1.0]));
    assert!(unpacks(&w));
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
    let research = |id: &str| tgdata::Research {
        technology: Id::from(id),
        grant: tgdata::Grant::Side,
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

#[test]
fn it_goes_to_the_regions_centre_for_an_enemy_it_only_remembers() {
    let mut w = testing::skirmish();
    rated_halves(&mut w);
    let sight = tgdata::Sight {
        range: 15.0,
        remote: 0.0,
    };
    w.rules.sights.insert(Id::from("squad"), sight);
    w.set_fog(tgdata::FogSetting::Explored);
    let mut ego = mood();
    likes(&mut ego, "squad", 500.0);
    ego.goal_engine.offensive_cv.min_cv_to_assign = 1.0;
    let mut p = planner(vec![ego]);
    let place = |w: &mut World, at: [f32; 2]| {
        w.units[0].position = at;
        testing::put_organization(w, 0, at);
        w.tick();
    };
    place(&mut w, [15.0, 25.0]);
    let enemy = crate::Piece::Organization(1);
    assert!(p.thought(&w, 1).contains(&Command::MoveOnto {
        organization: 0,
        piece: enemy,
    }));
    // Out of sight, it's looked for at its region's centre, by a plain move.
    let far = w.pathing.size() - 5.0;
    place(&mut w, [far, far]);
    w.time += 60.0;
    let orders = p.thought(&w, 1);
    let centre = w.regions.regions[0].centre;
    assert!(
        orders.contains(&Command::Move {
            organization: 0,
            to: centre,
            facing: None,
        }),
        "{orders:?}"
    );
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
    assert_eq!(wanted.factor(50.0), 0.25);
    assert_eq!(wanted.factor(100.0), 1.0);
    assert_eq!(wanted.factor(175.0), 2.5);
    assert_eq!(wanted.factor(1000.0), 4.0);
    let helped = Wanted {
        given: 50.0,
        ..wanted
    };
    assert_eq!(helped.factor(50.0), 1.0);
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
    assert_eq!(wanted.factor(0.0), 1.0);
    assert_eq!(wanted.factor(100.0), 3.0);
    assert_eq!(wanted.factor(200.0), 4.0);
    assert!(wanted.short(99.0) && !wanted.short(100.0));
    // Allies alone with enough: its own units add nothing, yet it still
    // wants them.
    let crowded = Wanted {
        allied: 400.0,
        ..wanted
    };
    assert_eq!(crowded.factor(0.0), crowded.factor(200.0));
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
            approach: match attack {
                true => super::planner::Approach::Attack,
                false => super::planner::Approach::Move,
            },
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
    let mut goal = fight(0, attack, 1000.0, w);
    if let super::planner::Work::Force { to, .. } = &mut goal.work {
        *to = [side / 2.0, side / 2.0];
    }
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

#[test]
fn an_attack_is_worth_more_to_a_side_with_no_source_of_supply() {
    let mut w = two_riflemen();
    let mut ego = mood();
    ego.goal_engine.offensive_cv.no_primary_supply_bonus = 500.0;
    let places = [[0.8, 0.5], [0.2, 0.5]];
    let worth = |w: &mut World, attack, set: &[usize]| fight_worth(&ego, w, places, attack, set);
    // After its units' directions are weighed, and with no units at all.
    assert_eq!(worth(&mut w, true, &[0]), 1500.0);
    assert_eq!(worth(&mut w, true, &[0, 1]), 1100.0);
    assert_eq!(worth(&mut w, true, &[]), 500.0);
    assert_eq!(worth(&mut w, false, &[0]), 1000.0);
    assert_eq!(worth(&mut w, false, &[]), 0.0);
    // A relay is no source.
    w.add_buildings(&[testing::building(9, 1, [10.0, 10.0])]);
    let supply = |relay| tgdata::Supply {
        range: 20.0,
        relay,
        stockpile_max: 0.0,
    };
    (w.rules.supplies).insert(Id::from("house"), supply(true));
    assert_eq!(worth(&mut w, true, &[0]), 1500.0);
    (w.rules.supplies).insert(Id::from("house"), supply(false));
    assert_eq!(worth(&mut w, true, &[0]), 1000.0);
    assert_eq!(worth(&mut w, true, &[]), 0.0);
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
        actor_preference: vec![tgdata::sai::ActorPreference {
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
    use tgdata::sai::ActorPreference;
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

#[test]
fn a_unit_stays_on_its_attack_when_one_nearby_is_ranked_higher() {
    use super::planner::Key;
    let mut w = testing::skirmish();
    rated_halves(&mut w);
    let goals = |w: &World| vec![fight(0, true, 1000.0, w), fight(1, true, 500.0, w)];
    let mut p = planner(vec![mood()]);
    p.serve(Member::Organization(0), Key::Attack(1));
    // It's locked on to its own.
    assert_eq!(
        shared_out(&p, &w, goals(&w)).get(&Member::Organization(0)),
        Some(&Key::Attack(1))
    );
    // Not locked, it stays while the higher shares its strength, and goes
    // where it's worth more once that doesn't.
    for (linked, goes) in [(2, Key::Attack(1)), (0, Key::Attack(0))] {
        let mut ego = mood();
        ego.goal_engine.combat.linked_region_distance = linked;
        ego.goal_engine.combat.attack_commit_distance = 0;
        let mut p = planner(vec![ego]);
        p.serve(Member::Organization(0), Key::Attack(1));
        assert_eq!(
            shared_out(&p, &w, goals(&w)).get(&Member::Organization(0)),
            Some(&goes)
        );
    }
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
    assert_eq!(air_attacks(&p.thought(&w, 1)).len(), 1);
    // Nothing went, but it plans again before 120 seconds are out.
    w.time += 90.0;
    assert!(air_attacks(&p.thought(&w, 1)).is_empty());
    w.time += 30.0;
    assert_eq!(air_attacks(&p.thought(&w, 1)).len(), 1);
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
    for order in p.thought(&w, 1) {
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
    assert_eq!(air_attacks(&q.thought(&w, 1)).len(), 1);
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
    let sight = tgdata::Sight {
        range: 18.0,
        remote: 0.0,
    };
    w.rules.sights.insert(Id::from("fighter"), sight);
    w.set_fog(tgdata::FogSetting::Full);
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
        (field.groups).retain(|g| !g.jobs.contains(&tgdata::AirJob::Recon));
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
    let mortar = tgdata::Weapon {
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

#[test]
fn it_never_moves_anything_to_bombard() {
    let w = mortar_and_house(10.0);
    let orders = planner(vec![likes_houses()]).thought(&w, 1);
    assert!(bombards(&orders).is_empty(), "{orders:?}");
}

#[test]
fn it_bombards_a_unit_only_while_its_fighting() {
    let mortar = tgdata::Weapon {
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
            at: [50.0, 10.0],
            seen: true,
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
    // But not from an attack it's held to.
    let goals = vec![fight(1, true, 1000.0, &w), shell_house(50.0)];
    let serving = shared_out(&p, &w, goals);
    assert_eq!(serving.get(&Member::Organization(0)), Some(&Key::Attack(1)));
}

/// [`mortar_and_house`], the mortar reaching `mortar`, with the house at
/// `house` and a bunker of player 1's at `[60.0, 10.0]` whose own
/// bombarding weapon reaches 50.
fn bunker_mortar_and_house(mortar: f32, house: [f32; 2]) -> World {
    let mut w = mortar_and_house(mortar);
    w.buildings[0].position = house;
    let mut bunker = testing::building(10, 1, [60.0, 10.0]);
    bunker.template = "bunker".into();
    bunker.fighter.weapons = vec![tgdata::Weapon {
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
    // Holding its one bombarder, the goal keeps off a mortarman that
    // could shell the house.
    let w = bunker_mortar_and_house(50.0, [50.0, 10.0]);
    let mut p = planner(vec![mood()]);
    p.serve(Member::Building(1), shelling.clone());
    let serving = shared_out(&p, &w, vec![shell_house(50.0)]);
    assert_eq!(serving.get(&Member::Building(1)), Some(&shelling));
    assert_eq!(serving.get(&Member::Organization(0)), None);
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

/// A mood using operation `id` on enemy buildings, worth `base`.
fn spies_on_buildings(ego: &mut Ego, id: &str, base: f32) {
    use tgdata::sai::{ActorRequirements, GeneralPower, Named, PowerLocation, PowerPriority};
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
                .insert(id.clone(), tgdata::Operation::Reveal { seconds: 10.0 });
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
    brings.resource.push(tgdata::sai::Generated {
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
fn it_never_uses_an_operation_its_mood_doesnt_list() {
    let w = general(100.0, &[50.0]);
    let mut ego = mood();
    spies_on_buildings(&mut ego, "other", 200.0);
    let orders = planner(vec![ego]).thought(&w, 1);
    assert!(operations(&orders).is_empty(), "{orders:?}");
}

#[test]
fn a_place_is_ruled_out_by_a_factor_below_its_minimum() {
    use tgdata::sai::{ActorRequirements, GeneralPower, PowerLocation, PowerPriority, Tally};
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
    use tgdata::sai::{ActorRequirements, GeneralPower, PowerLocation, PowerPriority};
    let mut w = general(100.0, &[50.0]);
    let crate_ = Id::from("house");
    w.rules
        .drops
        .insert(crate_.clone(), testing::building(9, 1, [0.0, 0.0]));
    let drop = tgdata::Operation::Drop(crate_.clone());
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
    w.units[0].shape = Some(tgdata::Shape::Circle { radius: 1.0 });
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
    let flare = |command: &str, on_thing| tgdata::Flare {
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
fn it_defends_a_place_its_ally_flares_where_it_has_nothing() {
    let mut w = allies();
    let at = [60.0, 20.0];
    let mut p = planner(vec![mood()]);
    let moves = |orders: Vec<Command>| {
        orders.contains(&Command::Move {
            organization: 0,
            to: at,
            facing: None,
        })
    };
    assert!(!moves(p.thought(&w, 1)));
    w.apply(3, flare("team_defend", None, crate::FlareAim::Place(at)))
        .unwrap();
    w.time += 60.0;
    let orders = p.thought(&w, 1);
    assert!(moves(orders.clone()), "{orders:?}");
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
fn it_goes_to_a_unit_its_ally_flares_for_defence() {
    let mut w = allies();
    w.units[1].position = [60.0, 20.0];
    let piece = crate::Piece::Organization(1);
    w.apply(3, flare("team_defend", None, crate::FlareAim::Thing(piece)))
        .unwrap();
    let orders = planner(vec![mood()]).thought(&w, 1);
    let to = w.centre(1);
    assert!(
        orders.contains(&Command::Move {
            organization: 0,
            to,
            facing: None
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

#[test]
fn it_attacks_an_enemy_its_ally_flares() {
    let mut w = with_flares(testing::skirmish());
    rated_halves(&mut w);
    let mut ego = mood();
    likes(&mut ego, "squad", -1000.0);
    ego.goal_engine.offensive_cv.min_cv_to_assign = 1.0;
    let attack = Command::Attack {
        organization: 0,
        to: w.centre(1),
    };
    let mut p = planner(vec![ego]);
    // Its mood would rather leave the enemy be.
    assert!(!p.thought(&w, 1).contains(&attack));
    let on = crate::FlareAim::Thing(crate::Piece::Organization(1));
    w.apply(3, flare("team_attack", Some(1), on)).unwrap();
    w.time += 60.0;
    let orders = p.thought(&w, 1);
    assert!(orders.contains(&attack), "{orders:?}");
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
    let moves = |to: Option<u32>| {
        let mut w = allies();
        w.apply(1, flare("team_defend", to, crate::FlareAim::Place(at)))
            .unwrap();
        let orders = planner(vec![mood()]).thought(&w, 1);
        orders.contains(&Command::Move {
            organization: 0,
            to: at,
            facing: None,
        })
    };
    assert!(moves(None));
    assert!(!moves(Some(3)));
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
    let to = w.centre(1);
    assert!(
        !orders.contains(&Command::Move {
            organization: 0,
            to,
            facing: None
        }),
        "{orders:?}"
    );
}

#[test]
fn it_explores_where_an_enemy_building_it_has_never_seen_stands() {
    let mut w = testing::with_buildings(allies(), &[testing::building(50, 2, [60.0, 60.0])]);
    let sight = tgdata::Sight {
        range: 15.0,
        remote: 0.0,
    };
    w.rules.sights.insert(Id::from("squad"), sight);
    w.set_fog(tgdata::FogSetting::Full);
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
    let sight = tgdata::Sight {
        range: 15.0,
        remote: 0.0,
    };
    w.rules.sights.insert(Id::from("squad"), sight);
    w.set_fog(tgdata::FogSetting::Full);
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
    w.set_fog(tgdata::FogSetting::Explored);
    w.tick();
    assert!(shares(&w, 1).iter().all(|&s| s == 1.0));
}

#[test]
fn an_explore_flare_draws_its_explorer() {
    let mut w = allies();
    let sight = tgdata::Sight {
        range: 15.0,
        remote: 0.0,
    };
    w.rules.sights.insert(Id::from("squad"), sight);
    w.set_fog(tgdata::FogSetting::Full);
    w.tick();
    w.rules.flares.insert(
        "explore_flare".into(),
        tgdata::Flare {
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
    let sight = tgdata::Sight {
        range: 15.0,
        remote: 0.0,
    };
    w.rules.sights.insert(Id::from("squad"), sight);
    w.set_fog(tgdata::FogSetting::Full);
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

/// Whether player 1's rifleman is sent to the building at [60, 60].
fn sent_to_building(orders: &[Command]) -> bool {
    orders.contains(&Command::Move {
        organization: 0,
        to: [60.0, 60.0],
        facing: None,
    })
}

#[test]
fn it_goes_to_defend_its_building_when_an_enemy_hits_it() {
    let mut w = testing::with_buildings(allies(), &[testing::building(9, 1, [60.0, 60.0])]);
    let mut p = planner(vec![mood()]);
    let orders = p.thought(&w, 1);
    assert!(!sent_to_building(&orders), "{orders:?}");
    w.time += 60.0;
    w.buildings[0].struck = Some(testing::struck(2, None, w.time));
    let orders = p.thought(&w, 1);
    assert!(sent_to_building(&orders), "{orders:?}");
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
        let w = super::fighting::wanted(&ego, &p, region, attack, thing);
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
    let allied = |attack| super::fighting::wanted(&mood(), &p, region, attack, false).allied;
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
        sent_to_building(&planner(vec![ego]).thought(&w, 1))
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

#[test]
fn a_hurt_supply_truck_waits_where_it_is_on_its_unpack_goal() {
    let mut w = with_flares(hurt(1.0));
    let mut truck = testing::truck();
    truck.owner = 1;
    truck.place([70.0, 70.0], [0.0, 1.0]);
    let truck = w.add_organization(&truck);
    for u in w.organizations[truck].units.clone() {
        w.units[u].health = 0.3 * w.max_health(u);
    }
    let on = crate::FlareAim::Thing(crate::Piece::Organization(truck));
    w.apply(1, flare("team_build", None, on)).unwrap();
    let mut p = planner(vec![recovers_only_above_1000()]);
    let orders = p.thought(&w, 1);
    assert_eq!(p.serving_of(truck), Some(&Key::Unpack(truck)));
    assert!(p.fighting.retreating(truck));
    let unpacks =
        |o: &Command| matches!(*o, Command::Unpack { organization, .. } if organization == truck);
    assert!(!orders.iter().any(unpacks), "{orders:?}");
    // A lone unit isn't offered Run, so it stays where it is.
    for order in orders
        .into_iter()
        .filter(|o| runs(std::slice::from_ref(o), truck))
    {
        assert!(w.apply(1, order).is_err());
    }
}

#[test]
fn ships_never_go_to_recover() {
    let mut w = hurt_and_flared(0.3);
    for u in w.organizations[1].units.clone() {
        w.units[u].domain = tgmap::Domain::Naval;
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
    let mut w = builder();
    let mut ego = mood();
    likes(&mut ego, "bunker", 100.0);
    ego.goal_engine.goal_priority.push(GoalPriority {
        goal_ids: Some(Id::from("CONSTRUCT")),
        minimum: 1000.0,
        ..Default::default()
    });
    let orders = planner(vec![ego.clone()]).thought(&w, 1);
    assert!(!builds(&orders), "{orders:?}");
    // In the other half, it adds nothing here.
    let away = crate::FlareAim::Place([60.0, 20.0]);
    w.apply(1, flare("team_build", None, away)).unwrap();
    let orders = planner(vec![ego.clone()]).thought(&w, 1);
    assert!(!builds(&orders), "{orders:?}");
    let here = crate::FlareAim::Place([20.0, 20.0]);
    w.apply(1, flare("team_build", None, here)).unwrap();
    let orders = planner(vec![ego]).thought(&w, 1);
    assert!(builds(&orders), "{orders:?}");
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
        .map_or(tgdata::Shape::Point, |o| o.shape);
    let room = tgmap::Obstacle::new(at, [0.0, 1.0], shape.padded(w.rules.building_padding));
    let zone = tgmap::Obstacle::new(first, room.facing, tgdata::Shape::Circle { radius: 2.0 });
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
    let sight = tgdata::Sight {
        range: 15.0,
        remote: 0.0,
    };
    w.rules.sights.insert(Id::from("squad"), sight);
    w.set_fog(tgdata::FogSetting::Explored);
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
        let mut memory = vec![super::picture::Known {
            piece: crate::Piece::Organization(1),
            at: w.centre(1),
            seen: false,
        }];
        let picture = super::picture::Picture::new(&w, 1, &mut memory);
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
    let liked = super::liking::priority(&ego, &picture, &picture.templates(piece), true);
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
    let upkeep = tgdata::Economy {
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
    // One that can't move goes by its strength as it stands.
    w.units[0].speed_max = 0.0;
    assert!(worth(&w) < whole);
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
    let orders = |w: &World| planner(vec![likes_bunkers()]).thought(w, 1);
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
            work: super::planner::Work::Sent {
                organization: 0,
                region: 0,
                order: None,
                bonus,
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
            work: super::planner::Work::Sent {
                organization: 0,
                region,
                order: None,
                bonus: 90.0,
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
    let attach = Command::Attach { organization: 1 };
    assert!(chosen.orders.contains(&attach), "{:?}", chosen.orders);
    let serving = chosen.serving.get(&Member::Organization(1));
    assert_eq!(serving, Some(&Key::Defend(0)));
}

/// The construct goal `p` makes of `w`: its priority, order and bonus.
fn construct_goal(p: &mut Planner, w: &World) -> (f32, Option<Command>, f32) {
    let mut memory = Vec::new();
    let picture = super::picture::Picture::new(w, 1, &mut memory);
    let goals = super::economy::goals(p, &picture);
    (goals.into_iter())
        .find_map(|g| match g.work {
            super::planner::Work::Sent { order, bonus, .. } => Some((g.priority, order, bonus)),
            _ => None,
        })
        .expect("a construct goal")
}

// computer-players#construct-in-progress
#[test]
fn its_construct_goal_keeps_the_builder_at_work_on_its_site_for_the_bonus() {
    let mut ego = likes_bunkers();
    ego.goal_engine.construction.construct_in_progress_bonus = 2000.0;
    // Repairs, which would work on the site too, are left out.
    ego.goal_engine.goal_priority.push(GoalPriority {
        goal_ids: Some(Id::from("REPAIR")),
        minimum: f32::MAX,
        ..Default::default()
    });
    let mut p = planner(vec![ego]);
    let mut w = abandoned_site(&mut p);
    let piece = site_of(&w);
    let repair = Command::Repair {
        organization: 0,
        piece,
    };
    // Nobody's working on it: no bonus, and its engineer is sent.
    let (idle, order, bonus) = construct_goal(&mut p, &w);
    assert_eq!((order, bonus), (Some(repair.clone()), 0.0));
    // Once it is, the goal gains the bonus apart from its priority, and
    // keeps the engineer without ordering it again.
    w.apply(1, repair.clone()).unwrap();
    let (busy, order, bonus) = construct_goal(&mut p, &w);
    assert_eq!((busy, order, bonus), (idle, None, 2000.0));
    let orders = p.thought(&w, 1);
    assert!(!orders.contains(&repair) && !builds(&orders), "{orders:?}");
    let served = p.served(Member::Organization(0));
    assert!(matches!(served, Some(Key::Construct(_))), "{served:?}");
}

#[test]
fn its_construct_goal_sends_no_second_builder_while_it_holds_one_at_work() {
    let mut p = planner(vec![likes_bunkers()]);
    let mut w = abandoned_site(&mut p);
    // Player 2's company becomes a second engineer of player 1's.
    let engineer = w.units[w.organizations[0].units[0]].fighter.clone();
    let u = w.organizations[1].units[0];
    w.units[u].fighter = engineer;
    w.organizations[1].owner = 1;
    let repair = |organization| Command::Repair {
        organization,
        piece: site_of(&w),
    };
    let (first, second) = (repair(0), repair(1));
    w.apply(1, second.clone()).unwrap();
    let key = Key::Construct(w.regions.at(w.middle(site_of(&w))).unwrap());
    p.serve(Member::Organization(1), key);
    let (_, order, bonus) = construct_goal(&mut p, &w);
    assert_eq!((order, bonus), (None, 2000.0));
    // With its builder there for a repair goal, it sends the free one.
    p.serve(Member::Organization(1), Key::Repair(0));
    let (_, order, bonus) = construct_goal(&mut p, &w);
    assert_eq!((order, bonus), (Some(first), 0.0));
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
    let sight = tgdata::Sight {
        range: 5.0,
        remote: 0.0,
    };
    w.rules.sights.insert(Id::from("squad"), sight);
    w.set_fog(tgdata::FogSetting::Explored);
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

#[test]
fn reacting_takes_on_only_enemies_already_fighting_when_too_weak() {
    let (w, _) = unseen_enemy();
    let mut ego = mood();
    ego.reactive_ai.min_attack_advantage = 100.0;
    let mut p = planner(vec![ego]);
    p.serve(Member::Organization(0), Key::Attack(0));
    assert_eq!(super::fighting::react(&mut p, &w, 1), []);
}

#[test]
fn reacting_leaves_a_unit_on_the_target_its_attack_sent_it_onto() {
    let (mut w, _) = unseen_enemy();
    let mut ego = mood();
    ego.reactive_ai.min_attack_advantage = 100.0;
    let mut p = planner(vec![ego]);
    p.serve(Member::Organization(0), Key::Attack(0));
    let onto = Command::MoveOnto {
        organization: 0,
        piece: crate::Piece::Organization(1),
    };
    w.apply(1, onto).unwrap();
    assert!(w.organizations[0].task.onto_enemy);
    assert_eq!(super::fighting::react(&mut p, &w, 1), []);
}

/// A mood whose regiments line up unless an attack goal's are in combat,
/// when they go wide, and on no goal go wide unless threatened.
fn formations_mood() -> Ego {
    use tgdata::sai::Formations;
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
            let picture = super::picture::Picture::new(&w, 1, &mut Vec::new());
            p.fighting.remember_strength(&picture);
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
    let sight = tgdata::Sight {
        range: 5.0,
        remote: 0.0,
    };
    w.rules.sights.insert(Id::from("squad"), sight);
    w.set_fog(tgdata::FogSetting::Explored);
    w.tick();
    assert!(!w.sees_units(1)[1]);
    assert_eq!(react(&w), [], "neither seen nor remembered");
}

/// A map of four regions in a row, `M1`, `M2` on the main land mass, a
/// strip of water `W`, and an islet `I`, with a company that's flown in.
fn shores() -> World {
    let mut w = testing::open_ground();
    for x in 26..30 {
        for y in 0..40 {
            w.pathing.set(tgmap::Tile::new(x, y), tgmap::Domain::Naval);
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
    // Not engaged, there's no fight to reinforce, and the recruiter is
    // on the main land mass, so nothing's dropped.
    w.organizations[ours].engaged.clear();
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
    let liked = super::liking::priority(&ego, &picture, &picture.templates(piece), true);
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
    let mut p = planner(vec![ego]);
    p.serve(Member::Organization(ours), Key::Attack(0));
    (w, p, ours)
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
    let mut w = w;
    replaced(&mut w, 0);
    let orders = super::fighting::react(&mut p, &w, 1);
    assert!(!p.fighting.retreating(0));
    let explore = Command::Explore {
        organization: 0,
        to,
    };
    assert!(orders.contains(&explore), "{orders:?}");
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
        let to_region = matches!(o, Command::Attack { .. } | Command::Move { .. });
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
    for (told, recovers) in [(Told::Orders, false), (Told::Target, true)] {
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
    chooses(&mut p, &w, vec![fight(0, false, 1000.0, &w)]);
    assert_eq!(p.serving_of(ours), None);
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
    // Its recover goal's priority is 500 × 0.8³.
    for (worth, joined, recovers) in [
        (200.0, true, true),
        (1000.0, true, false),
        (200.0, false, false),
    ] {
        let mut w = hurt(1.0);
        let mut p = planner(vec![locks_on_there()]);
        let goal = fight(0, true, worth, &w);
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
        let attack = Command::Attack {
            organization: ours,
            to,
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
            organization: 0,
            region,
            order: Some(Command::Build {
                organization: 0,
                template: w.buildings[site].template.clone(),
                at,
                facing: [0.0, 1.0],
            }),
            bonus: 0.0,
        },
    };
    chooses(&mut p, &w, vec![goal]);
    assert_eq!(p.serving_of(0), Some(&Key::Construct(region)));
    assert!(!p.fighting.retreating(0));
}

// computer-players#recover-before-defence
#[test]
fn an_explore_goal_sends_its_hurt_explorer_to_recover_and_keeps_it() {
    let mut w = fogged_allies();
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
    for (order, recovers) in [(Some(build), true), (None, false)] {
        let mut p = planner(vec![mood()]);
        let goal = Goal {
            key: Key::Construct(0),
            priority: 1000.0,
            cost: 0.0,
            work: Work::Sent {
                organization: 0,
                region: 0,
                order,
                bonus: 0.0,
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
        super::fighting::recover_order(&mut p, &w, 1, ours, false, from)
    };
    assert_eq!(order(None), None);
    let run = order(Some(w.regions.regions[0].centre));
    assert!(matches!(run, Some(Command::Run { .. })), "{run:?}");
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
    // Unpacking, it takes no orders.
    assert!(!runs(&orders, ours), "{orders:?}");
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
fn a_bombarded_division_hq_goes_over_to_its_recover_goal_while_unpacked() {
    for change in [None, Some("packing"), Some("unpacking")] {
        let (mut w, mut p, hq) = shelled_hq();
        let times = Some((w.time, w.time + 10.0));
        match change {
            Some("packing") => w.buildings[0].packing = times,
            Some(_) => w.buildings[0].unpacking = times,
            None => {}
        }
        let orders = super::fighting::react(&mut p, &w, 1);
        assert_eq!(p.serving_of(hq), Some(&Key::Recover(hq)), "{change:?}");
        assert!(p.fighting.retreating(hq));
        assert_eq!(p.served(Member::Building(0)), None);
        // It can't move, so nothing is sent.
        assert!(!orders.iter().any(|o| o.organization() == Some(hq)));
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
