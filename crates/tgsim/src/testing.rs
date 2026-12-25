//! What the crate's tests build their matches from.

use std::collections::HashMap;

use tgdata::{DeployPoints, Fighter, Id, Shape, SupplyEffect, Weapon};
use tgmap::{Domain, Obstacle, Packs, Pathing, Unpacks};

use crate::{Command, Notice, Player, Relation, Sides, TICK, World, distance};

pub(crate) fn member(id: u32, position: [f32; 2], speed: f32) -> tgmap::Member {
    tgmap::Member {
        id,
        template: "soldier".into(),
        position,
        facing: [0.0, 1.0],
        speed,
        shape: None,
        acceleration: 0.0,
        turn_rate: 0.0,
        trailer: None,
        ethereal: false,
        fighter: None,
        health: 1.0,
        lost: None,
        awake: false,
    }
}

/// The animations a template plays: its own set alone, dying one of
/// `deaths`.
pub fn plays(deaths: Vec<tgdata::Death>) -> Vec<tgdata::AnimationSet> {
    vec![tgdata::AnimationSet {
        deaths,
        ..tgdata::AnimationSet::default()
    }]
}

/// Two soldiers side by side facing +y, the slower one on the right,
/// who can also line up one behind the other.
pub(crate) fn world(pathing: Pathing) -> World {
    let formation = |id: &str, offsets| tgmap::Formation {
        id: id.into(),
        offsets,
        aggressive: false,
        organized: true,
        herding: false,
    };
    let mut o = organization(1, "squad", 7, member(2, [9.0, 10.0], 3.0));
    o.members.push(member(3, [11.0, 10.0], 2.0));
    o.formations = vec![
        formation("line", vec![[-1.0, 0.0], [1.0, 0.0]]),
        formation("file", vec![[0.0, 1.0], [0.0, -1.0]]),
    ];
    World::from_organizations(Sides::default(), pathing, &[o])
}

/// [`world`], its leader standing at the regiment's position, which is
/// its place.
pub(crate) fn led_from_its_place(pathing: Pathing) -> World {
    let mut w = world(pathing);
    w.units[0].position = w.organizations[0].position;
    w
}

/// An organization of `owner`'s of the one member `m`, facing +y in a
/// one-place formation with id "line".
pub(crate) fn organization(
    id: u32,
    template: &str,
    owner: u32,
    m: tgmap::Member,
) -> tgmap::Organization {
    tgmap::Organization {
        hq: None,
        id,
        template: template.into(),
        owner,
        position: None,
        facing: [0.0, 1.0],
        members: vec![m],
        formations: vec![tgmap::Formation {
            id: "line".into(),
            offsets: vec![[0.0, 0.0]],
            aggressive: false,
            organized: true,
            herding: false,
        }],
        formation: 0,
        combat: None,
        retreat: None,
        leader: None,
        operational_range: None,
        control_range: None,
        primary: None,
        slots: Vec::new(),
        morale: 1.0,
        experience: 0.0,
        efficiency: None,
        locked_bombard: false,
        uncommanded: false,
        unpacks: None,
    }
}

/// Has `player` move the organization at `organization` to `to`.
pub(crate) fn move_to(w: &mut World, player: u32, organization: usize, to: [f32; 2]) {
    w.apply(
        player,
        crate::Command::Move {
            organization,
            to,
            facing: None,
        },
    )
    .unwrap();
}

/// Gives `command` to one of `player`'s as a trigger does.
pub(crate) fn by_trigger(w: &mut World, player: u32, command: crate::Command) {
    w.triggers.ordering = true;
    let given = w.apply(player, command);
    w.triggers.ordering = false;
    given.unwrap();
}

/// Players 1 and 2 at war on open ground 40 across, with nothing on it.
pub(crate) fn open_ground() -> World {
    World::from_organizations(at_war(), Pathing::uniform(40, Domain::Land), &[])
}

/// Has `player` give `command` and the match plan it at once.
pub(crate) fn order(w: &mut World, player: u32, command: crate::Command) {
    w.apply(player, command).unwrap();
    w.plan_pending();
}

/// The steps in `seconds`.
pub(crate) fn steps_in(seconds: f32) -> usize {
    (seconds / TICK).round() as usize
}

pub(crate) fn run(world: &mut World, seconds: f32) {
    for _ in 0..(seconds / world.step()).round() as usize {
        world.tick();
    }
}

/// Ticks `w` until `done`, failing after `seconds`.
pub(crate) fn run_until(w: &mut World, seconds: f32, mut done: impl FnMut(&World) -> bool) {
    let end = w.time + seconds;
    while !done(w) {
        assert!(w.time < end, "not done in {seconds}s");
        w.tick();
    }
}

pub(crate) fn near(a: [f32; 2], b: [f32; 2]) -> bool {
    distance(a, b) < 1e-3
}

/// A lone vehicle at 10,10 facing +y.
pub(crate) fn vehicle(acceleration: f32, turn_rate: f32, trailer: Option<tgmap::Trailer>) -> World {
    let mut m = member(2, [10.0, 10.0], 2.0);
    (m.acceleration, m.turn_rate, m.trailer) = (acceleration, turn_rate, trailer);
    let mut o = organization(1, "tank", 7, m);
    o.formations[0].id = "lone".into();
    World::from_organizations(Sides::default(), Pathing::uniform(20, Domain::Land), &[o])
}

/// The main damage `weapon` does.
pub(crate) fn main_damage(weapon: &Weapon) -> tgdata::Damage {
    weapon
        .main_damage()
        .next()
        .expect("it does main damage")
        .clone()
}

pub(crate) fn rifle(range: f32, amount: f32) -> Weapon {
    Weapon {
        definition: None,
        id: None,
        performed: false,
        defends: false,
        range,
        min_range: 0.0,
        recharge: 2.0,
        mana_cost: 0.0,
        area: 0.0,
        max_targets: 0,
        full_within: 1.0,
        edge_damage: 1.0,
        volley_area: 0.0,
        target_location: false,
        targets: tgdata::Targets {
            required: vec![Id::from("enemy")],
            excluded: vec![Id::from("tank")],
        },
        hits: vec![tgdata::WeaponHit::main(tgdata::Damage {
            kind: Id::from("gunfire"),
            amount,
        })],
        centred_on_user: false,
        animation: None,
        idle_animation: None,
        turret_point: None,
        aimed_by: None,
        spawn_position: [0.0; 3],
        spawn_point: None,
        sounds: Vec::new(),
        effects: Default::default(),
        projectile: None,
        flight: None,
        bombard: false,
        vorpal: false,
        spell: false,
        enchanting: false,
        choice: Default::default(),
        shown: Default::default(),
    }
}

pub(crate) fn soldier(weapons: Vec<Weapon>) -> Fighter {
    Fighter {
        health: 100.0,
        defense: 0.0,
        capturable: false,
        destructible: true,
        targetable: true,
        resists: HashMap::new(),
        flags: vec![Id::from("infantry")],
        builds: Vec::new(),
        weapons,
        on_death: None,
        repairs: Vec::new(),
        bonus: Default::default(),
        check_resistance: false,
        attack_height: 1.45,
        notice: None,
        turrets: Vec::new(),
        mana: 0.0,
        soft: Shape::Point,
        target: Shape::Point,
        target_square: false,
        performer: false,
    }
}

/// An organization for each of `owners`, of one fighter each, the first at
/// 10,10 and each next 10 further along y.
pub(crate) fn battle(owners: &[u32], fighters: Vec<Fighter>, sides: Sides) -> World {
    let organizations = owners
        .iter()
        .zip(fighters)
        .enumerate()
        .map(|(i, (&owner, fighter))| {
            let mut m = member(i as u32 * 2 + 2, [10.0, 10.0 + 10.0 * i as f32], 2.0);
            m.fighter = Some(fighter);
            let mut o = organization(i as u32 * 2 + 1, "squad", owner, m);
            (o.operational_range, o.control_range) = (Some(34.0), Some(18.0));
            o.formations[0].aggressive = true;
            o
        })
        .collect::<Vec<_>>();
    let mut w =
        World::from_organizations(sides, Pathing::uniform(40, Domain::Land), &organizations);
    // So shots can be counted from when a fight starts.
    w.rules.engage_reaction = 0.0;
    w
}

/// Players 1 and 2 at war, and 3 allied to 1.
pub(crate) fn at_war() -> Sides {
    let side = |id, relations: &[u32]| Player {
        independent: false,
        ..player(id, None, relations, &[])
    };
    Sides {
        names: Default::default(),
        computers: Default::default(),
        people: Default::default(),
        players: vec![
            side(1, &[0, 3, 1]),
            side(2, &[3, 0, 3]),
            side(3, &[1, 3, 0]),
        ],
        teams: Vec::new(),
    }
}

/// Player 1's strong rifleman at 10,10 and player 2's weak one at
/// 10,30, out of each other's range; the first can also stand in a
/// wider line, which it fights in.
pub(crate) fn skirmish() -> World {
    let mut w = battle(
        &[1, 2],
        vec![
            soldier(vec![rifle(12.0, 50.0)]),
            soldier(vec![rifle(12.0, 10.0)]),
        ],
        at_war(),
    );
    w.units[1].position = [10.0, 30.0];
    put_organization(&mut w, 1, [10.0, 30.0]);
    let r = &mut w.organizations[0];
    // Only the second takes on what comes near it.
    r.formations[0].aggressive = false;
    r.formations.push(tgmap::Formation {
        id: "wide".into(),
        offsets: vec![[0.0, 0.0]],
        aggressive: false,
        organized: true,
        herding: false,
    });
    r.combat = Some(1);
    w
}

/// A bombarding weapon reaching `range`, hitting round where it lands.
pub(crate) fn mortar(range: f32) -> tgdata::Weapon {
    tgdata::Weapon {
        bombard: true,
        area: 2.0,
        ..rifle(range, 10.0)
    }
}

/// An unarmed building of `owner`'s with 100 health, 6 across and
/// square to the axes, at `position`, which is destroyed when its health
/// runs out.
pub(crate) fn building(id: u32, owner: u32, position: [f32; 2]) -> tgmap::Building {
    tgmap::Building {
        id,
        template: "house".into(),
        owner,
        position,
        facing: [0.0, -1.0],
        fighter: Fighter {
            flags: vec![Id::from("building")],
            destructible: true,
            // As in AA, its soft shape is its target shape.
            soft: Shape::Rect {
                width: 6.0,
                height: 6.0,
            },
            target: Shape::Rect {
                width: 6.0,
                height: 6.0,
            },
            ..soldier(Vec::new())
        },
        health: 1.0,
        zone: None,
        members: Vec::new(),
        obstacle: Some(Obstacle {
            position,
            facing: [0.0, -1.0],
            shape: Shape::Rect {
                width: 6.0,
                height: 6.0,
            },
            soft: Shape::Rect {
                width: 7.0,
                height: 7.0,
            },
        }),
        deploy: None,
        organization: None,
        awake: false,
        stockpile: 0.0,
        states: Vec::new(),
        uncommanded: false,
    }
}

/// A [`building`] of `template`.
pub(crate) fn building_of(
    template: &str,
    id: u32,
    owner: u32,
    position: [f32; 2],
) -> tgmap::Building {
    tgmap::Building {
        template: template.into(),
        ..building(id, owner, position)
    }
}

/// Player 1's rifleman at 10,10 and whatever buildings, on open ground.
pub(crate) fn siege(buildings: &[tgmap::Building]) -> World {
    let w = battle(&[1], vec![soldier(vec![rifle(12.0, 30.0)])], at_war());
    with_buildings(w, buildings)
}

/// `w` with `buildings` added, their ground blocked.
pub(crate) fn with_buildings(mut w: World, buildings: &[tgmap::Building]) -> World {
    for b in buildings {
        if let Some(o) = &b.obstacle {
            w.pathing.block(o);
        }
    }
    w.add_buildings(buildings);
    w
}

pub(crate) fn lost(building: usize, player: u32, by: u32) -> Notice {
    Notice::Lost {
        player,
        building,
        by,
    }
}

/// Player 2's city centred at 40,10 with a zone of 15 and a house of
/// its own, out of the rifleman's reach.
pub(crate) fn city() -> [tgmap::Building; 2] {
    let mut centre = building(30, 2, [40.0, 10.0]);
    centre.fighter.capturable = true;
    centre.fighter.destructible = false;
    centre.zone = Some(15.0);
    centre.members = vec![31];
    let mut house = building(31, 2, [40.0, 20.0]);
    house.fighter.destructible = false;
    [centre, house]
}

pub(crate) fn player(
    id: u32,
    team: Option<usize>,
    relations: &[u32],
    team_relations: &[u32],
) -> Player {
    let stored = |r: &[u32]| r.iter().map(|&r| Relation::from_u32(r).unwrap()).collect();
    Player {
        id,
        name: format!("kingdom_{id}"),
        color: String::new(),
        rgb: [1.0; 3],
        team,
        independent: team.is_none(),
        playable: team.is_some(),
        required: false,
        ai_profile: None,
        default_defeat: true,
        outcome: Default::default(),
        won_by_cities: false,
        resigned: false,
        nation: None,
        faction: None,
        relations: stored(relations),
        team_relations: stored(team_relations),
        stockpile: 0.0,
        default_stockpile: false,
        stockpile_bonus: 0.0,
        technologies: Vec::new(),
        handicap: None,
        barred: Vec::new(),
    }
}

/// Player 1's HQ at 20,20, commissioning a [`truck`] in a second, which it
/// puts out 6 to its left, on open ground with nothing else, in a match
/// that doesn't end.
pub(crate) fn headquarters() -> World {
    let mut hq = building(5, 1, [20.0, 20.0]);
    hq.deploy = Some(DeployPoints {
        creation: [0.0, 0.0],
        deployment: [-6.0, 0.0],
    });
    let mut w = open_ground();
    w.pathing.block(hq.obstacle.as_ref().unwrap());
    w.add_buildings(&[hq]);
    recruits(&mut w, "house", truck(), 1.0);
    // Nobody's out for having nothing, the sides with no base included.
    for p in 1..=3 {
        w.set_default_defeat(p, false);
    }
    w
}

/// Has buildings of template `building` commission `organization`, which
/// takes `seconds`.
pub(crate) fn recruits(
    w: &mut World,
    building: &str,
    organization: tgmap::Organization,
    seconds: f32,
) {
    let template = organization.template.clone();
    let list = w.rules.recruit_lists.entry(Id::from(building)).or_default();
    if !list.contains(&template) {
        list.push(template.clone());
    }
    w.rules.recruit_times.insert(template.clone(), seconds);
    w.rules.raisable.insert(template, organization);
}

/// Asks the building at `building` to commission an organization of `template`.
pub(crate) fn commission(building: usize, template: &str) -> Command {
    Command::Commission {
        building,
        template: Id::from(template),
    }
}

/// The way buildings face unless told otherwise.
pub(crate) const NORTH: [f32; 2] = tgmap::UNPACKED_FACING;

/// A truck that unpacks into an 8-wide depot, standing at the origin.
pub(crate) fn truck() -> tgmap::Organization {
    let mut depot = building_of("depot", 0, 0, [0.0, 0.0]);
    depot.obstacle.as_mut().unwrap().shape = Shape::Rect {
        width: 8.0,
        height: 8.0,
    };
    let mut m = member(0, [0.0, 0.0], 3.0);
    m.template = "truck".into();
    m.fighter = Some(soldier(Vec::new()));
    let mut t = organization(0, "truck", 0, m);
    t.formations[0].id = String::new();
    t.primary = Some(0);
    t.unpacks = Some(Unpacks {
        building: depot,
        room: Shape::Rect {
            width: 12.0,
            height: 12.0,
        },
        offset: [0.0, 0.0],
        seconds: 7.0,
    });
    t
}

/// A [`truck`] of `owner`'s at `at` facing +y, put on the map.
pub(crate) fn owned_truck(w: &mut World, owner: u32, at: [f32; 2]) -> usize {
    numbered_truck(w, 0, owner, at)
}

/// An [`owned_truck`] with id `id`.
pub(crate) fn numbered_truck(w: &mut World, id: u32, owner: u32, at: [f32; 2]) -> usize {
    let mut t = truck();
    t.owner = owner;
    t.renumber(id);
    t.place(at, [0.0, 1.0]);
    w.add_organization(&t)
}

/// Stands building 0 in organization 7000, a `regiment_hq_unpacked`, as a
/// map stores a Division HQ, packing into a `regiment_hq` truck, and
/// raises the regiment that makes, which it gives.
pub(crate) fn stored_hq(w: &mut World) -> usize {
    stored_hq_as(w, |_| {})
}

/// [`stored_hq`], its organization stored as `tweak` has it.
pub(crate) fn stored_hq_as(w: &mut World, tweak: impl FnOnce(&mut tgmap::Organization)) -> usize {
    let mut packs = packs();
    packs.truck.template = "regiment_hq".into();
    w.rules
        .packing
        .insert(w.buildings[0].template.clone(), packs);
    let mut within = tgmap::Organization {
        id: 7000,
        template: "regiment_hq_unpacked".into(),
        members: Vec::new(),
        ..raised_company(w, w.buildings[0].owner)
    };
    tweak(&mut within);
    w.buildings[0].organization = Some(Box::new(within));
    w.raise_stored_organizations();
    w.buildings[0].unpacked_from.expect("raised")
}

/// Has player 1 unpack organization 0 at 30,40 facing [`NORTH`], and runs
/// until it's unpacked into a building, which it gives.
pub(crate) fn unpack_hq(w: &mut World) -> usize {
    w.apply(1, unpack(0, [30.0, 40.0])).unwrap();
    run_until(w, 30.0, |w| w.organizations[0].unpacked_into.is_some());
    w.organizations[0].unpacked_into.unwrap()
}

/// [`unpack_hq`], run on until the building's done unpacking.
pub(crate) fn unpacked_hq(w: &mut World) -> usize {
    let b = unpack_hq(w);
    run_until(w, 10.0, |w| !w.buildings[b].busy());
    b
}

/// Unpacks the organization at `organization` at `at`, facing [`NORTH`].
pub(crate) fn unpack(organization: usize, at: [f32; 2]) -> Command {
    Command::Unpack {
        organization,
        at,
        facing: NORTH,
    }
}

/// Sends the organization at `organization` after the one at `enemy`.
pub(crate) fn pursue(organization: usize, enemy: usize) -> Command {
    Command::Pursue {
        organization,
        enemy: crate::Piece::Organization(enemy),
        unit: None,
    }
}

/// `orders` given as a group, under no selection.
pub(crate) fn group(orders: Vec<Command>) -> Command {
    Command::Group {
        orders,
        selection: None,
    }
}

/// A plane like the game's, flying in what it's given for.
pub(crate) fn airlift() -> tgdata::Airlift {
    tgdata::Airlift {
        transport: "plane".into(),
        speed: 7.0,
        turn_radius: 18.0,
        height: 17.0,
        taxi_height: 1.0,
        delay: 0.4,
    }
}

/// The depot packing into [`truck`], facing east.
pub(crate) fn packs() -> Packs {
    Packs {
        truck: truck(),
        offset: [0.0, 0.0],
        facing: [1.0, 0.0],
        seconds: 7.0,
        health_min: 0.5,
    }
}

pub(crate) fn amounts(of: &[(&str, f32)]) -> tgdata::Amounts {
    let mut a = tgdata::Amounts::default();
    for &(kind, amount) in of {
        a.set(kind, amount);
    }
    a
}

/// What cargo cost, as a save holds it: an amount for each resource, none
/// once it's being put out.
pub(crate) fn saved_cost(w: &World, cost: Option<&(f32, tgdata::Amounts)>) -> Vec<f32> {
    let economy = &w.rules.economy;
    let money = crate::economy::money(economy);
    cost.map_or_else(Vec::new, |&(paid, _)| {
        let each = economy.resources.iter();
        each.map(|r| if r.id.as_str() == money { paid } else { 0.0 })
            .collect()
    })
}

/// AA's resources: money bought with, ammo and oil kept up, and the
/// organization and building limits.
pub(crate) fn aa_resources() -> Vec<tgdata::ResourceKind> {
    use tgdata::ResourceKind as R;
    let free = || amounts(&[("money", 0.0)]);
    vec![
        R::stockpiled("money"),
        R::upkeep("ammo", amounts(&[("money", 2.0)])),
        R::upkeep("oil", amounts(&[("money", 3.0)])),
        R::upkeep("unit_limit_provided", free()),
        R::limited("unit_limit_consumed", "unit_limit_provided"),
        R::upkeep("building_limit_provided", free()),
        R::limited("building_limit_consumed", "building_limit_provided"),
    ]
}

/// [`headquarters`] earning and keeping up like a Corps HQ, its trucks
/// like a Division HQ's and the depot they unpack into earning twice
/// theirs, with the game's limits and shortfall prices, and player 1
/// holding 500.
pub(crate) fn economy() -> World {
    let mut w = headquarters();
    let economy = |cost, production, upkeep| tgdata::Economy {
        cost: amounts(cost),
        production: amounts(production),
        upkeep: amounts(upkeep),
        ..Default::default()
    };
    w.rules.economies.insert(
        Id::from("house"),
        economy(
            &[],
            &[("money", 25.0), ("ammo", 20.0), ("oil", 10.0)],
            &[("building_limit_consumed", 1.0)],
        ),
    );
    w.rules.economies.insert(
        Id::from("truck"),
        economy(
            &[("money", 250.0)],
            &[
                ("money", 12.0),
                ("ammo", 5.0),
                ("oil", 2.0),
                ("unit_limit_provided", 6.0),
            ],
            &[("building_limit_consumed", 1.0)],
        ),
    );
    w.rules.economies.insert(
        Id::from("depot"),
        economy(
            &[],
            &[
                ("money", 25.0),
                ("ammo", 10.0),
                ("oil", 5.0),
                ("unit_limit_provided", 6.0),
            ],
            &[("building_limit_consumed", 1.0)],
        ),
    );
    w.rules.economy = tgdata::EconomyRules {
        resources: aa_resources(),
        limited_max: 20.0,
        stockpile_max: 99999.0,
        ..Default::default()
    };
    w.set_stockpile(1, 500.0);
    w
}

/// An organization of three soldiers of `owner`'s, which with each soldier
/// keeps up ammo.
pub(crate) fn company(w: &mut World, owner: u32) -> usize {
    let organization = raised_company(w, owner);
    w.add_organization(&organization)
}

/// A [`company`] yet to be put on the map, taking a place under the
/// organization limit.
pub(crate) fn raised_company(w: &mut World, owner: u32) -> tgmap::Organization {
    let members = (0..3).map(|i| member(20 + i, [5.0 + i as f32, 5.0], 1.0));
    let mut organization = truck();
    organization.template = "company".into();
    organization.owner = owner;
    organization.members = members.collect();
    organization.unpacks = None;
    organization.primary = None;
    organization.formations[0].offsets = vec![[0.0, 0.0]; 3];
    let economy = |upkeep| tgdata::Economy {
        upkeep: amounts(upkeep),
        ..Default::default()
    };
    w.rules.economies.insert(
        Id::from("company"),
        economy(&[("ammo", 10.0), ("unit_limit_consumed", 1.0)]),
    );
    w.rules
        .economies
        .insert(Id::from("soldier"), economy(&[("ammo", 2.0)]));
    organization
}

pub(crate) fn supply(range: f32, relay: bool, stockpile_max: f32) -> tgdata::Supply {
    tgdata::Supply {
        range,
        relay,
        stockpile_max,
    }
}

pub(crate) fn logistics(attachments: Option<u32>) -> tgdata::Logistics {
    tgdata::Logistics {
        supply_used: attachments.is_none(),
        detached: false,
        shortfall_damage: 0.01,
        attachments,
        recruit_full: false,
    }
}

/// [`economy`] with its HQ supplying 30 around it, a Division HQ's
/// truck of player 1's that takes two companies at 30,30 (organization 0)
/// and a company of three at 26,20 (organization 1), detached.
pub(crate) fn division() -> World {
    let mut w = economy();
    w.rules
        .supplies
        .insert(Id::from("house"), supply(30.0, false, 0.0));
    w.rules
        .logistics
        .insert(Id::from("truck"), logistics(Some(2)));
    w.rules
        .logistics
        .insert(Id::from("company"), logistics(None));
    w.rules.resupply_rates.insert(Id::from("soldier"), 0.5);
    w.rules
        .recruit_lists
        .insert(Id::from("depot"), vec![Id::from("company")]);
    numbered_truck(&mut w, 50, 1, [30.0, 30.0]);
    let mut c = raised_company(&mut w, 1);
    c.renumber(60);
    c.primary = Some(0);
    c.control_range = Some(18.0);
    for m in &mut c.members {
        m.fighter = Some(soldier(Vec::new()));
    }
    c.place([26.0, 20.0], [0.0, 1.0]);
    w.add_organization(&c);
    for u in w.organizations[1].units.clone() {
        w.units[u].template = "soldier".into();
    }
    w
}

/// [`division`] a couple of seconds on, its company attached and in
/// supply.
pub(crate) fn supplied_division() -> World {
    let mut w = division();
    w.apply(1, Command::Attach { organization: 1 }).unwrap();
    run(&mut w, 2.0);
    assert!(w.organizations[1].in_supply);
    w
}

pub(crate) fn effect(range: f32, resupply: f32, supplied: bool, requires: &[&str]) -> SupplyEffect {
    SupplyEffect {
        range,
        resupply,
        supplied,
        requires: requires.iter().map(|&p| Id::from(p)).collect(),
    }
}

pub(crate) fn kind(properties: &[&str]) -> tgdata::Kind {
    tgdata::Kind {
        properties: properties.iter().map(|&p| Id::from(p)).collect(),
        ..tgdata::Kind::default()
    }
}

/// Measures combat values in `w` against an average of 100 health, no
/// defense, speed 2 and 10 damage, and gives `template` the figures of a
/// rifleman doing `damage` every 2 seconds at range 12.
pub(crate) fn rate(w: &mut World, template: &str, damage: f32) {
    w.rules.combat_means = crate::CombatMeans {
        attack: 10.0,
        defense: 0.0,
        speed: 2.0,
        health: 100.0,
    };
    let profile = tgdata::CombatProfile {
        health: 100.0,
        defense: 0.0,
        speed: Some(2.0),
        abilities: vec![tgdata::CombatAbility {
            damage,
            range: 12.0,
            area: 0.0,
            played: 0.0,
            recharge: 2.0,
            ignored: false,
            projectile: false,
            bombard: false,
            requires: Vec::new(),
        }],
        bias: 0.0,
    };
    w.rules.combat_profiles.insert(template.into(), profile);
}

/// A hit by player `by`'s `from` at tick `at`, of any damage.
pub(crate) fn struck(by: u32, from: Option<crate::Target>, at: f32) -> crate::Struck {
    crate::Struck {
        used: crate::combat::UseKind::Attack,
        from,
        by,
        at,
        filter: tgdata::ANY_DAMAGE,
        damage: 1.0,
    }
}

/// Has the unit at `k` hit the unit at `u` just now, as kill credit
/// remembers it.
pub(crate) fn hit_by(w: &mut World, u: usize, k: usize) {
    let by = w.organizations[w.units[k].organization].owner;
    let struck = Some(struck(by, Some(crate::Target::Unit(k)), w.time));
    w.units[u].struck = struck;
    let r = w.units[u].organization;
    w.organizations[r].struck = struck;
}

/// Engages the organization at `r` with `enemies` there and then, its
/// members handed the first as on joining a fight.
pub(crate) fn engage(w: &mut World, r: usize, enemies: Vec<crate::Piece>) {
    w.organizations[r].engaged = enemies;
    w.hand_out_target(r, true);
}

/// Puts the organization at `r` at `at`, its own position with it, for
/// one a test moves by hand.
pub(crate) fn put_organization(w: &mut World, r: usize, at: [f32; 2]) {
    w.organizations[r].position = at;
    w.organizations[r].banner = crate::Banner::at(at);
}

/// Moves the unit at `u` to `at` at once, its organization with it.
pub(crate) fn shift(w: &mut World, u: usize, at: [f32; 2]) {
    let unit = &mut w.units[u];
    (unit.position, unit.previous) = (at, at);
    let r = unit.organization;
    put_organization(w, r, at);
}

/// An operation that summons `template`, which nobody commands if it's
/// put down where it's aimed.
pub(crate) fn summoning(template: &str) -> tgdata::Operation {
    tgdata::Operation::Summon(tgdata::Summon {
        template: Id::from(template),
        main_land: false,
        one_at_a_time: false,
        unique: None,
        controllable: false,
    })
}
