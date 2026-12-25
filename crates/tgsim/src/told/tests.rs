use crate::testing::*;

use tgdata::{Id, Turret, Weapon};

use crate::{Command, State, World};

/// Player 2's bunker, id 20, at (10, 24) facing the siege's unarmed
/// soldier, id 2, to its south: it defends itself with a `Gun` that
/// reaches only 1, and its performer's
/// `Shell` (range 30, 10 damage, 16 seconds to recharge) is on a turret
/// that starts `start` degrees round, turns 90° a second and aims within
/// `sweep` degrees.
fn bunker(start: f32, sweep: f32, bombard: bool) -> World {
    let mut bunker = building(20, 2, [10.0, 24.0]);
    bunker.fighter.weapons = vec![
        Weapon {
            definition: Some(Id::from("Shell")),
            performed: true,
            aimed_by: Some(0),
            recharge: 16.0,
            bombard,
            ..rifle(30.0, 10.0)
        },
        Weapon {
            definition: Some(Id::from("Gun")),
            ..rifle(1.0, 1.0)
        },
    ];
    bunker.fighter.notice = Some(20.0);
    bunker.fighter.performer = true;
    bunker.fighter.turrets = vec![Turret {
        turn_rate: 90f32.to_radians(),
        sweep: sweep.to_radians(),
        start: start.to_radians(),
        reset: None,
        offset: [0.0; 2],
        node: None,
    }];
    let mut w = siege(&[bunker]);
    w.units[0].fighter = Some(soldier(Vec::new()));
    w.buildings[0].awake = true;
    w
}

/// [`skirmish`] with player 1's rifleman performing its rifle as the
/// Rifle ability, reaching 25, and player 2's unarmed soldier out of its
/// control range, so it wouldn't fire by itself.
fn performing_skirmish() -> World {
    let mut w = skirmish();
    w.units[1].position = [10.0, 32.0];
    w.units[1].fighter = Some(soldier(Vec::new()));
    w.units[0].fighter_mut().performer = true;
    let rifle = &mut w.units[0].fighter_mut().weapons[0];
    (rifle.definition, rifle.performed, rifle.range) = (Some(Id::from("Rifle")), true, 25.0);
    w
}

/// Tells `thing` to use `ability`, an ability definition in the data, on
/// `target`, as player 1, whose `thing` needn't be.
fn tell(w: &mut World, thing: u32, ability: &str, target: u32) {
    let ability = Id::from(ability);
    w.rules.ability_definitions.insert(ability.clone());
    let command = Command::Ability {
        thing,
        ability,
        target,
    };
    w.check(1, &command).unwrap();
    w.apply(1, command).unwrap();
}

fn health(w: &World) -> f32 {
    w.units[0].health
}

#[test]
fn a_building_uses_its_performers_ability_only_once_when_told() {
    let mut w = bunker(0.0, 360.0, false);
    run(&mut w, 3.0);
    assert!(!w.buildings[0].noticed.is_empty());
    assert_eq!(health(&w), 100.0);
    // Named whatever the case.
    tell(&mut w, 20, "shell", 2);
    w.tick();
    assert_eq!(health(&w), 90.0);
    assert_eq!(w.buildings[0].shot.map(|(_, weapon)| weapon), Some(0));
    // What it was told to fire at is where its shot's heard.
    let at = w.position(crate::Target::Unit(0));
    assert_eq!(w.buildings[0].shot_at.map(|t| w.aimed_point(t)), Some(at));
    run(&mut w, 40.0);
    assert_eq!(health(&w), 90.0);
}

#[test]
fn the_use_is_refused_where_it_cant_be_made_now() {
    let refused = |w: &mut World, ability: &str, target: u32| {
        tell(w, 20, ability, target);
        assert!(w.told.is_empty());
        run(w, 3.0);
        assert_eq!(health(w), 100.0);
    };
    // Out of range, and nothing brings it closer.
    let mut w = bunker(0.0, 360.0, false);
    w.units[0].position = [10.0, -10.0];
    refused(&mut w, "Shell", 2);
    // Within its least range.
    let mut w = bunker(0.0, 360.0, false);
    w.buildings[0].fighter.weapons[0].min_range = 15.0;
    refused(&mut w, "Shell", 2);
    // Outside its turret's arc, to its left.
    let mut w = bunker(90.0, 70.0, false);
    refused(&mut w, "Shell", 2);
    // What it doesn't fire on.
    let mut w = bunker(0.0, 360.0, false);
    w.buildings[0].fighter.weapons[0]
        .targets
        .excluded
        .push(Id::from("infantry"));
    refused(&mut w, "Shell", 2);
    // An ability it doesn't have, or one that isn't its performer's.
    let mut w = bunker(0.0, 360.0, false);
    refused(&mut w, "Bomb", 2);
    refused(&mut w, "Gun", 2);
    // Nothing of those ids.
    let mut w = bunker(0.0, 360.0, false);
    refused(&mut w, "Shell", 99);
    refused(&mut w, "Shell", 1);
    // Still recharging.
    let mut w = bunker(0.0, 360.0, false);
    tell(&mut w, 20, "Shell", 2);
    run(&mut w, 5.0);
    tell(&mut w, 20, "Shell", 2);
    assert!(w.told.is_empty());
    run(&mut w, 3.0);
    assert_eq!(health(&w), 90.0);
}

#[test]
fn its_turret_turns_to_the_target_before_the_shot() {
    // Pointing 90° off the soldier, it takes a second to turn.
    let mut w = bunker(90.0, 360.0, false);
    tell(&mut w, 20, "Shell", 2);
    run(&mut w, 0.9);
    assert_eq!(health(&w), 100.0);
    run(&mut w, 0.2);
    assert_eq!(health(&w), 90.0);
    assert_eq!(w.buildings[0].turrets[0].yaw, 0.0);
    assert!(w.told.is_empty());
}

#[test]
fn a_shot_whose_target_dies_while_the_turret_turns_goes_off_at_once_at_the_body() {
    let destroyed_as_it_turns = |area: f32| {
        let mut w = bunker(90.0, 360.0, false);
        w.buildings[0].fighter.weapons[0].area = area;
        let shed = building(30, 1, [10.0, 4.0]);
        w.add_buildings(&[shed]);
        tell(&mut w, 20, "Shell", 30);
        run(&mut w, 0.5);
        let yaw = w.buildings[0].turrets[0].yaw;
        w.buildings[1].state = State::Destroyed(w.time);
        w.tick();
        assert!(w.told.is_empty());
        assert_eq!(w.buildings[0].turrets[0].yaw, yaw);
        w
    };
    let w = destroyed_as_it_turns(2.0);
    assert_eq!(
        w.buildings[0].shot.map(|(tick, _)| tick),
        Some(w.time - crate::TICK)
    );
    // What can't be fired at the ground fires nothing, and stays charged.
    let w = destroyed_as_it_turns(0.0);
    assert_eq!(w.buildings[0].shot, None);
    assert!(w.buildings[0].fired_ago[0].is_infinite());
}

#[test]
fn the_shot_is_bombardment_as_its_ability_is_flagged() {
    for bombard in [true, false] {
        let mut w = bunker(0.0, 360.0, bombard);
        tell(&mut w, 20, "Shell", 2);
        w.tick();
        assert_eq!(health(&w), 90.0);
        assert_eq!(!w.organizations[0].bombarded.is_empty(), bombard);
    }
}

#[test]
fn a_units_range_bonuses_reach_what_its_told_to_fire_on() {
    // 30 off, beyond the rifle's bare 25 but not the 35 it bombards to.
    let mut w = performing_skirmish();
    w.units[1].position = [10.0, 40.0];
    w.units[0].fighter_mut().weapons[0].bombard = true;
    let longer = tgdata::CombatEffect {
        bombard_range: 10.0,
        ..Default::default()
    };
    w.rules.combat_effects.insert(Id::from("longer"), longer);
    tell(&mut w, 2, "Rifle", 4);
    assert!(w.told.is_empty());
    w.grant(1, Id::from("longer"));
    tell(&mut w, 2, "Rifle", 4);
    run(&mut w, 2.0);
    assert_eq!(w.units[1].health, 50.0);
}

#[test]
fn a_unit_can_be_told_and_is_stopped_first() {
    let mut w = performing_skirmish();
    let to = [30.0, 10.0];
    move_to(&mut w, 1, 0, to);
    run(&mut w, 1.0);
    // Its enemy can tell it, too.
    w.rules.ability_definitions.insert(Id::from("Rifle"));
    let command = Command::Ability {
        thing: 2,
        ability: Id::from("Rifle"),
        target: 4,
    };
    w.apply(2, command).unwrap();
    run(&mut w, 3.0);
    assert_eq!(w.units[1].health, 50.0);
    assert!(!w.organizations[0].travelling);
    assert_ne!(w.destination(0), to);
}

#[test]
fn a_unit_is_stopped_whatever_it_is_told_to_use_on_whatever() {
    let to = [30.0, 10.0];
    let stopped = |ability: &str, target: u32, performer: bool| {
        let mut w = performing_skirmish();
        w.units[0].fighter_mut().performer = performer;
        move_to(&mut w, 1, 0, to);
        run(&mut w, 1.0);
        tell(&mut w, 2, ability, target);
        run(&mut w, 1.0);
        w.destination(0) != to
    };
    // An ability it hasn't, or a target that's a regiment of several.
    assert!(stopped("Mortar", 4, true));
    assert!(stopped("Rifle", 3, true));
    // But not for an id that names nothing, nor without a performer.
    assert!(!stopped("Rifle", 99, true));
    assert!(!stopped("Rifle", 4, false));
}

#[test]
fn an_ability_defined_nowhere_in_the_data_doesnt_even_stop_it() {
    let to = [30.0, 10.0];
    let mut w = performing_skirmish();
    move_to(&mut w, 1, 0, to);
    run(&mut w, 1.0);
    let command = Command::Ability {
        thing: 2,
        ability: Id::from("Rifle"),
        target: 4,
    };
    w.apply(1, command).unwrap();
    run(&mut w, 1.0);
    assert_eq!(w.destination(0), to);
    assert_eq!(w.units[1].health, 100.0);
}

#[test]
fn what_is_outside_any_regiment_is_held_to_no_experience_limits() {
    // A building's, which no level ever reaches.
    let mut w = bunker(0.0, 360.0, false);
    w.buildings[0].fighter.weapons[0].choice.levels = [Some(1), None];
    tell(&mut w, 20, "Shell", 2);
    w.tick();
    assert_eq!(health(&w), 90.0);
    // A lone unit's, as a lone unit is raised: its own template.
    let lone = |alone: bool| {
        let mut w = performing_skirmish();
        if alone {
            w.organizations[0].template = w.units[0].template.clone();
        }
        let rifle = &mut w.units[0].fighter_mut().weapons[0];
        rifle.choice.levels = [Some(1), None];
        tell(&mut w, 2, "Rifle", 4);
        run(&mut w, 1.0);
        w.units[1].health
    };
    assert_eq!(lone(true), 50.0);
    assert_eq!(lone(false), 100.0);
}

#[test]
fn a_use_is_refused_on_what_is_immune_to_it_or_lacking_what_it_requires() {
    // A use that only scares, on what keeps fear off.
    let mut w = bunker(0.0, 360.0, false);
    w.rules
        .enchantment_types
        .insert(Id::from("scared"), Id::from("fear"));
    let brave = tgdata::CombatEffect {
        immune: vec![Some(Id::from("fear"))],
        ..Default::default()
    };
    w.rules.combat_effects.insert(Id::from("brave"), brave);
    w.units[0].properties.push(crate::Held {
        property: Id::from("brave"),
        until: f32::INFINITY,
        by: None,
    });
    w.buildings[0].fighter.weapons[0].hits = vec![tgdata::WeaponHit {
        targets: Default::default(),
        on_user: false,
        does: tgdata::Does::Give {
            property: Id::from("scared"),
            seconds: 10.0,
        },
    }];
    tell(&mut w, 20, "Shell", 2);
    assert!(w.told.is_empty());
    w.units[0].properties.clear();
    tell(&mut w, 20, "Shell", 2);
    assert_eq!(w.told.len(), 1);
    // One needing a property the building doesn't hold.
    let mut w = bunker(0.0, 360.0, false);
    w.buildings[0].fighter.weapons[0].choice.requires = vec![Id::from("howitzers")];
    tell(&mut w, 20, "Shell", 2);
    assert!(w.told.is_empty());
}

#[test]
fn a_told_unit_turns_its_turret_to_the_target_before_the_shot() {
    let mut w = performing_skirmish();
    let fighter = w.units[0].fighter_mut();
    fighter.weapons[0].aimed_by = Some(0);
    // Facing behind, 2 seconds from the target.
    fighter.turrets = vec![Turret {
        turn_rate: 90f32.to_radians(),
        sweep: 360f32.to_radians(),
        start: 180f32.to_radians(),
        reset: None,
        offset: [0.0; 2],
        node: None,
    }];
    tell(&mut w, 2, "Rifle", 4);
    run(&mut w, 1.5);
    assert_eq!(w.units[1].health, 100.0);
    run(&mut w, 1.0);
    assert_eq!(w.units[1].health, 50.0);
    assert_eq!(w.units[0].facing, [0.0, 1.0]);
}

#[test]
fn a_told_unit_decides_nothing_else_while_its_turret_turns() {
    let mut w = performing_skirmish();
    // An armed enemy in its reach, which it would take on by itself.
    w.units[1].position = [10.0, 20.0];
    w.units[1].fighter = Some(soldier(vec![rifle(12.0, 1.0)]));
    let fighter = w.units[0].fighter_mut();
    fighter.weapons[0].aimed_by = Some(0);
    fighter.turrets = vec![Turret {
        turn_rate: 90f32.to_radians(),
        sweep: 360f32.to_radians(),
        start: 180f32.to_radians(),
        reset: None,
        offset: [0.0; 2],
        node: None,
    }];
    w.tick();
    tell(&mut w, 2, "Rifle", 4);
    run(&mut w, 1.5);
    assert_eq!(w.units[1].health, 100.0);
    run(&mut w, 1.0);
    assert_eq!(w.units[1].health, 50.0);
}

#[test]
fn a_told_unit_without_a_turret_faces_the_target_at_once() {
    let mut w = performing_skirmish();
    // To its right, though it turns only a radian a second on the move.
    w.units[1].position = [32.0, 10.0];
    w.units[0].turn_radius = 2.0;
    tell(&mut w, 2, "Rifle", 4);
    w.tick();
    assert!(near(w.units[0].facing, [1.0, 0.0]));
    assert_eq!(w.units[1].health, 50.0);
}

#[test]
fn a_lone_unit_is_named_by_its_organizations_id() {
    let mut w = bunker(0.0, 360.0, false);
    // As a lone unit is raised: its own template, sharing its id.
    let r = w.units[0].organization;
    w.organizations[r].template = w.units[0].template.clone();
    w.units[0].id = w.organizations[r].id;
    let id = w.units[0].id;
    tell(&mut w, 20, "Shell", id);
    w.tick();
    assert_eq!(health(&w), 90.0);
}

#[test]
fn a_building_not_yet_woken_recharges_what_its_told_to_use() {
    let mut w = bunker(0.0, 360.0, false);
    w.buildings[0].awake = false;
    // Far enough off not to wake it, still in the shell's reach.
    w.buildings[0].fighter.notice = Some(5.0);
    tell(&mut w, 20, "Shell", 2);
    w.tick();
    assert_eq!(health(&w), 90.0);
    run(&mut w, 17.0);
    assert!(!w.buildings[0].awake);
    tell(&mut w, 20, "Shell", 2);
    w.tick();
    assert_eq!(health(&w), 80.0);
}

#[test]
fn a_unit_of_a_routing_regiment_fires_until_its_rout_sets_it_walking() {
    // Routing, but standing for now, with nowhere yet to run to.
    let mut w = performing_skirmish();
    let later = w.time + 100.0;
    w.organizations[0].mind = crate::Mind::Routing {
        to: None,
        until: later,
        retry: later,
    };
    tell(&mut w, 2, "Rifle", 4);
    run(&mut w, 1.0);
    assert_eq!(w.units[1].health, 50.0);
    // Its turret still turning as the rout sets it off, the use is gone.
    let mut w = turreted_skirmish();
    tell(&mut w, 2, "Rifle", 4);
    w.tick();
    assert_eq!(w.told.len(), 1);
    w.organizations[0].morale = 0.0;
    w.rout(0);
    run(&mut w, 3.0);
    assert!(w.told.is_empty());
    assert_eq!(w.units[1].health, 100.0);
}

#[test]
fn a_paratrooper_under_his_parachute_fires_and_carries_on_falling() {
    let mut w = performing_skirmish();
    let at = w.units[0].position;
    w.units[0].descent = Some(crate::Descent::new(1000.0, at, at));
    tell(&mut w, 2, "Rifle", 4);
    run(&mut w, 1.0);
    assert_eq!(w.units[1].health, 50.0);
    let descent = w.units[0].descent.expect("still falling");
    assert!(descent.height < 1000.0);
}

#[test]
fn a_shot_told_while_routing_or_coming_down_still_waits_for_its_key_point() {
    let aiming = || {
        let mut w = performing_skirmish();
        let mut sets = plays(Vec::new());
        sets[0].lengths.insert("attack1".into(), 1.0);
        sets[0].keys.insert("attack1".into(), 0.5);
        let template = w.units[0].template.clone();
        w.rules.animation_sets.insert(template, sets);
        w.units[0].fighter_mut().weapons[0].animation = Some("attack1".into());
        w
    };
    let mut routing = aiming();
    let later = routing.time + 100.0;
    routing.organizations[0].mind = crate::Mind::Routing {
        to: None,
        until: later,
        retry: later,
    };
    let mut falling = aiming();
    let at = falling.units[0].position;
    falling.units[0].descent = Some(crate::Descent::new(1000.0, at, at));
    for mut w in [routing, falling] {
        tell(&mut w, 2, "Rifle", 4);
        run(&mut w, 0.4);
        assert_eq!(w.units[1].health, 100.0);
        run(&mut w, 0.6);
        assert_eq!(w.units[1].health, 50.0);
    }
}

#[test]
fn a_told_use_and_a_defending_weapon_on_its_turret_both_turn_it() {
    // `combat#told-use-shared-defender-turret`: its gun, reaching the
    // soldier too, turns the turret alongside the shell, so it gets round
    // in half the time and both fire.
    let mut w = bunker(90.0, 360.0, false);
    let gun = &mut w.buildings[0].fighter.weapons[1];
    (gun.range, gun.aimed_by, gun.recharge) = (30.0, Some(0), 100.0);
    tell(&mut w, 20, "Shell", 2);
    run(&mut w, 0.6);
    assert_eq!(health(&w), 89.0);
    assert!(w.told.is_empty());
}

#[test]
fn a_told_use_and_a_units_defending_weapon_on_its_turret_both_turn_it() {
    // `combat#told-use-shared-defender-turret`: as on a building.
    let mut w = turreted_skirmish();
    let gun = Weapon {
        defends: true,
        aimed_by: Some(0),
        recharge: 100.0,
        ..rifle(30.0, 1.0)
    };
    let fighter = w.units[0].fighter_mut();
    fighter.weapons.push(gun);
    fighter.notice = Some(30.0);
    w.units[0].fired_ago.push(f32::INFINITY);
    w.units[0].defender = Some(crate::Defender {
        noticed: vec![crate::Piece::Organization(1)],
        awake: true,
        aimed: vec![None; 2],
        ..Default::default()
    });
    tell(&mut w, 2, "Rifle", 4);
    run(&mut w, 1.1);
    assert_eq!(w.units[1].health, 49.0);
    assert!(w.told.is_empty());
}

#[test]
fn a_plane_pays_for_what_its_told_to_use_from_its_sortie() {
    let mut w = crate::airfields::tests::field();
    // Sent off somewhere else, so it bombs nothing by itself.
    let attack = Command::AirAttack {
        base: crate::airfields::tests::BASE,
        at: [100.0, 100.0],
        on: None,
    };
    w.apply(1, attack).unwrap();
    w.tick();
    let u = w.sorties[0].plane.expect("off");
    let bomb = &mut w.units[u].fighter_mut().weapons[0];
    (bomb.definition, bomb.performed) = (Some(Id::from("Bomb")), true);
    // Hitting at once, not falling.
    bomb.flight = None;
    w.units[u].fighter_mut().performer = true;
    let (plane, house) = (w.units[u].id, w.buildings[2].id);
    let whole = w.buildings[2].health;
    let told = |w: &mut World, mana: f32| {
        w.units[u].position = [80.0, 40.0];
        w.sorties[0].mana = mana;
        tell(w, plane, "Bomb", house);
        w.tick();
        w.sorties[0].mana
    };
    // Its bombs cost 5.
    assert_eq!(told(&mut w, 3.0), 3.0);
    assert_eq!(w.buildings[2].health, whole);
    assert_eq!(told(&mut w, 8.0), 3.0);
    assert!(w.buildings[2].health < whole);
}

#[test]
fn a_plane_told_to_use_an_ability_hangs_where_it_is_facing_the_target() {
    let mut w = crate::airfields::tests::field();
    let attack = Command::AirAttack {
        base: crate::airfields::tests::BASE,
        at: [100.0, 100.0],
        on: None,
    };
    w.apply(1, attack).unwrap();
    run_until(&mut w, 20.0, |w| w.sorties[0].stage == crate::Stage::Out);
    let u = w.sorties[0].plane.expect("off");
    let bomb = &mut w.units[u].fighter_mut().weapons[0];
    (bomb.definition, bomb.performed, bomb.range) = (Some(Id::from("Bomb")), true, 200.0);
    // Hitting at once, not falling.
    bomb.flight = None;
    w.units[u].fighter_mut().performer = true;
    w.sorties[0].mana = 100.0;
    let (plane, house) = (w.units[u].id, w.buildings[2].id);
    tell(&mut w, plane, "Bomb", house);
    w.tick();
    let at = w.units[u].position;
    let [x, y] = w.buildings[2].position;
    let to = crate::normalised([x - at[0], y - at[1]]).unwrap();
    assert!(near(w.units[u].facing, to));
    assert!(w.units[u].shot.is_some());
    // It never flies on, nor home.
    run(&mut w, 30.0);
    assert_eq!(w.units[u].position, at);
    assert_eq!(w.units[u].previous, at);
    assert_eq!(w.sorties[0].stage, crate::Stage::Out);
    // Shot down, it still comes down.
    let hit = crate::combat::Hit::strike(crate::Target::Unit(u), 1000.0, 2, None);
    w.land(hit);
    w.tick();
    assert_eq!(w.sorties[0].stage, crate::Stage::Falling);
}

#[test]
fn a_held_plane_fires_only_what_its_told_to_not_its_sorties_attacks() {
    let mut w = crate::airfields::tests::field();
    // Sent to bomb the ground the house stands on.
    let attack = Command::AirAttack {
        base: crate::airfields::tests::BASE,
        at: [80.0, 50.0],
        on: None,
    };
    w.apply(1, attack).unwrap();
    run_until(&mut w, 20.0, |w| w.sorties[0].stage == crate::Stage::Out);
    let u = w.sorties[0].plane.expect("off");
    let bomb = &mut w.units[u].fighter_mut().weapons[0];
    (bomb.definition, bomb.performed, bomb.range) = (Some(Id::from("Bomb")), true, 200.0);
    // Hitting at once, not falling.
    bomb.flight = None;
    w.units[u].fighter_mut().performer = true;
    (w.sorties[0].mana, w.buildings[2].health) = (100.0, 1000.0);
    let (plane, house) = (w.units[u].id, w.buildings[2].id);
    tell(&mut w, plane, "Bomb", house);
    w.tick();
    assert_eq!(w.sorties[0].mana, 95.0);
    // Facing the spot it was sent to bomb, recharged and paid for, it
    // still drops nothing more by itself.
    run(&mut w, 30.0);
    assert_eq!(w.sorties[0].mana, 95.0);
    assert_eq!(w.buildings[2].health, 925.0);
    // But it fires again when told.
    tell(&mut w, plane, "Bomb", house);
    w.tick();
    assert_eq!(w.sorties[0].mana, 90.0);
}

#[test]
fn a_units_stop_drops_its_use_under_way_whether_or_not_its_told_one_is_taken() {
    let mut w = performing_skirmish();
    w.units[0].fighter_mut().weapons[0].choice.lasts = 5.0;
    tell(&mut w, 2, "Rifle", 4);
    w.tick();
    assert!(w.units[0].used_till > w.time);
    tell(&mut w, 2, "Mortar", 4);
    assert_eq!(w.units[0].used_till, 0.0);
}

#[test]
fn a_unit_playing_its_landing_keeps_its_use_through_a_stop() {
    let mut w = performing_skirmish();
    w.units[0].fighter_mut().weapons[0].choice.lasts = 5.0;
    tell(&mut w, 2, "Rifle", 4);
    w.tick();
    let used_till = w.units[0].used_till;
    // Just down by parachute, a second of landing still to play.
    w.units[0].summoning_till = w.time + 1.0;
    tell(&mut w, 2, "Mortar", 4);
    assert_eq!(w.units[0].used_till, used_till);
    // Once it's played, the stop drops it.
    w.units[0].summoning_till = w.time;
    tell(&mut w, 2, "Mortar", 4);
    assert_eq!(w.units[0].used_till, 0.0);
}

#[test]
fn a_buildings_use_goes_on_past_a_refused_one_and_gives_way_to_a_taken_one() {
    // A quarter turn from the soldier, a second's turning.
    let mut w = bunker(90.0, 360.0, false);
    tell(&mut w, 20, "Shell", 2);
    run(&mut w, 0.5);
    tell(&mut w, 20, "Gun", 2);
    run(&mut w, 0.6);
    assert_eq!(health(&w), 90.0);
    let mut w = bunker(90.0, 360.0, false);
    let shed = building(30, 1, [34.0, 24.0]);
    w.add_buildings(&[shed]);
    tell(&mut w, 20, "Shell", 2);
    run(&mut w, 0.5);
    tell(&mut w, 20, "Shell", 30);
    assert_eq!(w.told.len(), 1);
    assert_eq!(w.told[0].target, crate::Target::Building(1));
}

/// [`performing_skirmish`] with the rifle on a turret facing behind, 2
/// seconds' turning from the target.
fn turreted_skirmish() -> World {
    let mut w = performing_skirmish();
    let fighter = w.units[0].fighter_mut();
    fighter.weapons[0].aimed_by = Some(0);
    fighter.turrets = vec![Turret {
        turn_rate: 90f32.to_radians(),
        sweep: 360f32.to_radians(),
        start: 180f32.to_radians(),
        reset: None,
        offset: [0.0; 2],
        node: None,
    }];
    w
}

#[test]
fn a_told_use_is_dropped_when_the_unit_sets_off_before_its_shot() {
    let told = |walked: bool| {
        let mut w = turreted_skirmish();
        tell(&mut w, 2, "Rifle", 4);
        w.tick();
        assert_eq!(w.told.len(), 1);
        if walked {
            move_to(&mut w, 1, 0, [30.0, 10.0]);
        }
        run(&mut w, 3.0);
        assert!(w.told.is_empty());
        w.units[1].health
    };
    assert_eq!(told(false), 50.0);
    assert_eq!(told(true), 100.0);
}

#[test]
fn the_walk_back_to_its_place_after_the_stop_drops_a_told_use() {
    let mut w = turreted_skirmish();
    // Out of its place in the regiment, though still in the rifle's reach.
    w.units[0].position = [14.0, 10.0];
    tell(&mut w, 2, "Rifle", 4);
    assert_eq!(w.told.len(), 1);
    run(&mut w, 3.0);
    assert!(w.told.is_empty());
    assert_eq!(w.units[1].health, 100.0);
}
