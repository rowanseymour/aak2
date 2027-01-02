//! Buildings falling and changing hands, and cities going to whoever
//! holds their zone.

use map::Zone;

use crate::triggers::Happening;
use crate::{Notice, Piece, Relation, State, Target, World};

impl World {
    /// Deals with a building out of health: `by` captures it if it can be
    /// captured, else it's destroyed if it can be, else disabled.
    /// Only being destroyed ends a siege on it ([buildings#siege-timing]).
    ///
    /// [buildings#siege-timing]: ../../../docs/spec/buildings.toml
    pub(crate) fn fall(&mut self, b: usize, by: Option<u32>) {
        let now = self.time;
        let takeable = self.takeable(b);
        // It comes to nothing whether it's taken or destroyed, but a thing
        // that can't be only stops working.
        let lost = by.is_some() && takeable || self.buildings[b].fighter.destructible;
        let upgrading = lost && self.drop_upgrade(b);
        let building = &mut self.buildings[b];
        building.health = 0.0;
        building.drop_aim();
        if let Some(by) = by.filter(|_| takeable) {
            building.health = self.rules.capture_health * building.max_health();
            self.change_hands(b, by);
            self.happen(Happening::Captured {
                building: b,
                player: by,
            });
        } else if building.fighter.destructible {
            let ring = self.ring_of(b);
            self.note_death(Target::Building(b));
            self.score_building_fall(b);
            let building = &self.buildings[b];
            let (owner, struck) = (building.owner, building.struck);
            if let Some(by) = self.killer(struck, owner) {
                self.credit_fall(b, by, false);
                self.pay_for_lair(b, self.owner(by));
            }
            self.remove(b, State::Destroyed(now));
            // `buildings#upgrade-cancelled`
            if !upgrading {
                self.tell_destroyed(owner, Piece::Building(b));
            }
            self.set_off_death(Target::Building(b));
            // What could have been sold pays its owner as if it had been.
            if self.sells(b) {
                self.pay_sale(b);
            }
            // Those sharing its health have none left either.
            for o in ring {
                if !self.buildings[o].gone() {
                    self.fall(o, by);
                }
            }
        } else {
            building.state = State::Disabled;
        }
    }

    /// Deals with a building brought to no health by a hit that captures
    /// nothing: one that could be captured is left in use with 1 health
    /// instead ([buildings#not-captured-at-no-health]).
    ///
    /// [buildings#not-captured-at-no-health]: ../../../docs/spec/buildings.toml
    pub(crate) fn fall_unclaimed(&mut self, b: usize) {
        match self.takeable(b) {
            true => self.buildings[b].health = 1.0,
            false => self.fall(b, None),
        }
    }

    /// Whether the building at `b` is one damage can capture: a site isn't
    /// until it's finished, and cities and their buildings change hands by
    /// who holds them instead ([combat#actor-organization-types]).
    ///
    /// [combat#actor-organization-types]: ../../../docs/spec/combat.toml
    pub(crate) fn takeable(&self, b: usize) -> bool {
        let building = &self.buildings[b];
        building.fighter.capturable && !building.constructing && !self.of_city(Target::Building(b))
    }

    /// The centre of the city the building at `b` belongs to, if it's one
    /// of a city's buildings but not its centre.
    pub fn city_of(&self, b: usize) -> Option<usize> {
        let id = self.buildings[b].id;
        (0..self.buildings.len()).find(|&c| {
            let centre = &self.buildings[c];
            c != b && centre.zone.is_some() && !centre.gone() && centre.members.contains(&id)
        })
    }

    /// The buildings still there of the city the building at `b` belongs to
    /// or is the centre of, `b` among them; `b` alone where it's in none.
    pub fn city_buildings(&self, b: usize) -> Vec<usize> {
        let centre = self.city_of(b).unwrap_or(b);
        let members = &self.buildings[centre].members;
        let of_city = |o: &usize| {
            let other = &self.buildings[*o];
            !other.gone() && members.contains(&other.id)
        };
        let others = (0..self.buildings.len()).filter(|o| *o != centre);
        std::iter::once(centre)
            .chain(others.filter(of_city))
            .collect()
    }

    /// Has `owner` capture a building, and the rest of its city if it's
    /// one's centre, telling both sides.
    pub(crate) fn change_hands(&mut self, b: usize, owner: u32) {
        let taken = &self.buildings[b];
        log::debug!("{} {} taken by player {owner}", taken.template, taken.id);
        // Each side's told only of what it sees, but a side always sees its
        // own: the loser's told while it's still theirs, the taker once it
        // is.
        self.notices.push(Notice::Lost {
            player: taken.owner,
            building: b,
            by: owner,
        });
        self.score_capture(b, owner);
        self.turn_out(b);
        self.hand_over(b, owner);
        self.hand_town_over(b, owner, true);
        self.notices.push(Notice::Captured {
            player: owner,
            building: b,
        });
    }

    /// Gives a building, and the rest of its city if it's one's centre, to
    /// `owner`, as a capture does but telling no one.
    pub(crate) fn hand_over(&mut self, b: usize, owner: u32) {
        let ids = &self.buildings[b].members;
        let members: Vec<usize> = (0..self.buildings.len())
            .filter(|&i| i != b && ids.contains(&self.buildings[i].id))
            .collect();
        for i in std::iter::once(b).chain(members) {
            self.drop_queue(i);
            self.drop_upgrade(i);
            // An HQ that changes side loses its organizations.
            if let Some(hq) = self.hq_of(i) {
                self.detach_all(hq);
            }
            let building = &mut self.buildings[i];
            building.owner = owner;
            building.captured = Some(self.time);
            building.drop_aim();
            building.rally = None;
            // A relay has to connect on its new side.
            building.supply.judged = false;
            self.join_new_side(crate::targets::Thing::Building(i));
            self.go_over(i, owner);
        }
    }

    /// Hands each city to whoever holds its zone, as long as the side
    /// holding it has none of its own there to keep it.
    pub(crate) fn occupy(&mut self) {
        for c in 0..self.buildings.len() {
            let destroyed = self.buildings[c].gone();
            let Some(zone) = self.buildings[c].zone.filter(|_| !destroyed) else {
                continue;
            };
            if let Some(winner) = self.holder(c, zone)
                && winner != self.buildings[c].owner
            {
                self.change_hands(c, winner);
                self.happen(Happening::Captured {
                    building: c,
                    player: winner,
                });
            }
        }
    }

    /// The things with some weight in the zone of the city centred on
    /// `c`, each with its owner and its weight: its combat value times
    /// its health's share. Independent sides' and nobody's don't count,
    /// nor does the centre, nor what flies.
    pub(crate) fn occupants(&self, c: usize, zone: f32) -> Vec<(u32, f32)> {
        self.occupants_in(c, &self.pathing.zone(self.buildings[c].position, zone))
    }

    /// [`World::occupants`], given the city's zone as laid.
    fn occupants_in(&self, c: usize, zone: &Zone) -> Vec<(u32, f32)> {
        (self.occupying(c, zone, |_| true))
            .map(|(t, weight)| (self.owner(t), weight))
            .collect()
    }

    /// Each thing [`World::occupants`] counts in `zone`, the zone of the
    /// city centred on `c`, of the sides `of` picks, with its weight.
    pub(crate) fn occupying<'a>(
        &'a self,
        c: usize,
        zone: &'a Zone,
        of: impl Fn(u32) -> bool + 'a,
    ) -> impl Iterator<Item = (Target, f32)> + 'a {
        let flies =
            |t| matches!(t, Target::Unit(u) if self.rules.flying.contains(&self.units[u].template));
        self.targets()
            .filter(move |&t| of(self.owner(t)))
            .filter(move |&t| t != Target::Building(c) && !flies(t) && self.in_zone(zone, t))
            .filter(|&t| self.contends(self.owner(t)))
            .filter_map(|t| {
                self.fighter(t)?;
                let weight = self.current_target_value(t);
                // A base is one even with nothing left in its stock
                // ([buildings#occupant-weight]).
                //
                // [buildings#occupant-weight]: ../../../docs/spec/buildings.toml
                let site = matches!(t, Target::Building(b) if self.buildings[b].constructing);
                let base = !site && !self.airbase(t).hangar.is_empty();
                (weight > 0.0 || base).then_some((t, weight))
            })
    }

    /// Whether the building at `c` is the centre of an owned city that's
    /// contested ([buildings#city-contested]).
    ///
    /// [buildings#city-contested]: ../../../docs/spec/buildings.toml
    pub(crate) fn contested(&self, c: usize) -> bool {
        let centre = &self.buildings[c];
        let owner = centre.owner;
        let owned = !centre.gone() && self.sides.player(owner).is_some();
        let Some(zone) = centre.zone.filter(|_| owned) else {
            return false;
        };
        let occupants = self.occupants(c, zone);
        if occupants.is_empty() {
            return false;
        }
        let weight = |of: &dyn Fn(u32) -> bool| occupants_weight(&occupants, of);
        let enemies = weight(&|o| self.sides.relation(o, owner) == Relation::Enemy);
        // With none of its own there, it's about to change hands or only an
        // ally is there to face them.
        let own = weight(&|o| o == owner);
        (own > 0.0 || enemies <= 0.0) && weight(&|o| self.sides.friendly(owner, o)) <= enemies
    }

    /// Notes whether anyone is in the city centred on the besieged building
    /// at `c`, and returns whether the last of them has just gone.
    pub(crate) fn emptied(&mut self, c: usize) -> bool {
        let centre = &self.buildings[c];
        let besieged = centre.besieged.is_some();
        let occupied = (centre.zone.filter(|_| besieged))
            .is_some_and(|zone| !self.occupants(c, zone).is_empty());
        let was = std::mem::replace(&mut self.buildings[c].occupied, occupied);
        besieged && was && !occupied
    }

    /// Who should hold the city centred on `c` ([buildings#city-ownership]).
    ///
    /// [buildings#city-ownership]: ../../../docs/spec/buildings.toml
    fn holder(&self, c: usize, zone: f32) -> Option<u32> {
        let owner = self.buildings[c].owner;
        let sides = &self.sides;
        let owned = sides.player(owner).is_some();
        let zone = self.pathing.zone(self.buildings[c].position, zone);
        // Most cities have something of their owner's in them, which is
        // quicker to find than to weigh everyone there.
        let mut defenders = self.occupying(c, &zone, |o| o == owner);
        if owned && defenders.any(|(_, weight)| weight > 0.0) {
            return Some(owner);
        }
        let occupants = self.occupants_in(c, &zone);
        let weight = |of: &dyn Fn(u32) -> bool| occupants_weight(&occupants, of);
        let threatened = |p| weight(&|o| sides.relation(o, p) == Relation::Enemy) > 0.0;
        if owned && !threatened(owner) {
            return Some(owner);
        }
        let held = |p| weight(&|o| o == p);
        let ids = || sides.players.iter().map(|p| p.id);
        ids()
            .filter(|&p| held(p) > 0.0 && !threatened(p))
            .find(|&p| {
                ids()
                    .filter(|&o| o != p && sides.friendly(p, o))
                    .all(|ally| held(ally) <= held(p) && !threatened(ally))
            })
    }
}

/// How much of `occupants` is of the sides `of` picks.
fn occupants_weight(occupants: &[(u32, f32)], of: impl Fn(u32) -> bool) -> f32 {
    (occupants.iter())
        .filter(|(o, _)| of(*o))
        .map(|(_, w)| w)
        .sum()
}

#[cfg(test)]
mod tests {
    use crate::testing::*;

    use map::{Domain, Tile};

    use crate::{Command, Notice, Piece, State, World};

    /// What `w`'s sides have been told of buildings changing hands.
    fn captures(w: &World) -> Vec<Notice> {
        let notices = w.notices.iter().cloned();
        notices
            .filter(|n| matches!(n, Notice::Lost { .. } | Notice::Captured { .. }))
            .collect()
    }

    fn captured(building: usize, player: u32) -> Notice {
        Notice::Captured { player, building }
    }

    #[test]
    fn taking_a_building_earns_the_regiment_of_the_unit_that_took_it() {
        let mut bunker = building(20, 2, [10.0, 20.0]);
        bunker.fighter.capturable = true;
        let mut w = siege(&[bunker]);
        let levels = data::Levels {
            levels: vec![data::Level {
                required: 0.0,
                property: "squad_level_0".into(),
            }],
            fake_value: None,
        };
        w.rules.experience_levels.insert("squad".into(), levels);
        // Only the capture counts here, not the engagement before it.
        w.rules.experience_gains.engage_multiplier = 0.0;
        rate(&mut w, "soldier", 10.0);
        rate(&mut w, "house", 10.0);
        let mut fixed = w.rules.combat_profiles[&data::Id::from("house")].clone();
        fixed.speed = None;
        w.rules.combat_profiles.insert("house".into(), fixed);
        run(&mut w, 30.0);
        assert_eq!(w.buildings[0].owner, 1);
        // Worth 0.8 of the rifleman that took it.
        let gain = 0.5 + 0.5 * 0.8;
        assert!((w.organizations[0].experience - gain).abs() < 1e-3);
    }

    #[test]
    fn a_standing_citys_building_is_disabled_rather_than_captured_or_left_in_use() {
        let mut buildings = city();
        buildings[1].fighter.capturable = true;
        buildings[1].fighter.destructible = false;
        let owner = buildings[1].owner;
        for by in [None, Some(owner + 1)] {
            let mut w = siege(&buildings);
            match by {
                Some(_) => w.fall(1, by),
                None => w.fall_unclaimed(1),
            }
            let b = &w.buildings[1];
            assert_eq!((b.owner, b.state, b.health), (owner, State::Disabled, 0.0));
        }
    }

    #[test]
    fn a_site_out_of_health_is_destroyed_rather_than_captured_or_left_in_use() {
        for by in [None, Some(1)] {
            let mut bunker = building(20, 2, [10.0, 20.0]);
            bunker.fighter.capturable = true;
            bunker.fighter.destructible = true;
            let mut w = siege(&[bunker]);
            w.buildings[0].constructing = true;
            match by {
                Some(_) => w.fall(0, by),
                None => w.fall_unclaimed(0),
            }
            assert!(matches!(w.buildings[0].state, State::Destroyed(_)));
            assert_eq!(w.buildings[0].owner, 2);
        }
    }

    #[test]
    fn buildings_out_of_health_are_captured_destroyed_or_disabled() {
        let mut bunker = building(20, 2, [10.0, 20.0]);
        bunker.fighter.capturable = true;
        let mut pillbox = building(21, 2, [20.0, 10.0]);
        pillbox.fighter.destructible = true;
        let mut house = building(22, 2, [0.0, 10.0]);
        house.fighter.destructible = false;
        let mut w = siege(&[bunker, pillbox, house]);
        assert!(!w.pathing.passable(Tile::new(10, 5), Domain::Land));
        run(&mut w, 30.0);
        // Its new owner's rifle leaves it be at the share it's left with.
        let b = &w.buildings[0];
        assert_eq!((b.owner, b.state), (1, State::Standing));
        assert!((b.health - 30.0).abs() < 1e-3);
        assert!(b.captured.is_some());
        assert!(matches!(w.buildings[1].state, State::Destroyed(_)));
        assert!(w.pathing.passable(Tile::new(10, 5), Domain::Land));
        // What can be neither destroyed nor captured is fired on only as
        // ordered.
        assert_eq!(w.buildings[2].health, 100.0);
        let attack = Command::Pursue {
            organization: 0,
            enemy: Piece::Building(2),
            unit: None,
        };
        w.apply(1, attack).unwrap();
        run(&mut w, 30.0);
        assert_eq!(w.buildings[2].state, State::Disabled);
        assert_eq!(w.buildings[2].owner, 2);
        assert_eq!(w.units[0].target, None);
        assert_eq!(captures(&w), [lost(0, 2, 1), captured(0, 1)]);
        let destroyed = Notice::Destroyed {
            owner: 2,
            what: Piece::Building(1),
        };
        assert_eq!(w.notices.iter().filter(|&n| *n == destroyed).count(), 1);
    }

    #[test]
    fn only_things_that_are_told_of_post_a_notice_as_they_wear_away() {
        let helper = building_of("helper", 20, 2, [10.0, 24.0]);
        let mut w = siege(&[helper, building(21, 2, [20.0, 10.0])]);
        w.rules.untold.insert("helper".into());
        for template in ["helper", "house"] {
            w.rules.decays.insert(template.into(), 50.0);
        }
        run(&mut w, 5.0);
        let gone = |b: &crate::Building| matches!(b.state, State::Destroyed(_));
        assert!(w.buildings.iter().all(gone));
        let house = Notice::Destroyed {
            owner: 2,
            what: Piece::Building(1),
        };
        let told = |n: &&Notice| matches!(n, Notice::Destroyed { .. });
        assert_eq!(w.notices.iter().filter(told).collect::<Vec<_>>(), [&house]);
    }

    #[test]
    fn a_lone_unit_is_told_of_by_its_own_template() {
        for untold in [false, true] {
            let mut w = siege(&[]);
            let template = w.units[0].template.clone();
            w.organizations[0].template = template.clone();
            assert!(w.lone(0));
            if untold {
                w.rules.untold.insert(template);
            }
            w.destroy(0);
            assert_eq!(w.notices.is_empty(), untold);
        }
    }

    #[test]
    fn a_destroyed_building_sets_off_its_on_death_ability_where_it_stood() {
        // Blasting 30 within 20 of it, the rifleman 14 off.
        let mut blast = rifle(0.0, 30.0);
        (blast.area, blast.spell) = (20.0, true);
        let fallen = |destructible: bool| {
            let mut pillbox = building(20, 2, [10.0, 24.0]);
            pillbox.fighter.destructible = destructible;
            pillbox.fighter.on_death = Some(blast.clone());
            let mut w = siege(&[pillbox]);
            w.fall(0, None);
            w.units[0].health
        };
        assert_eq!(fallen(true), 70.0);
        // Only disabled, it isn't dead.
        assert_eq!(fallen(false), 100.0);
    }

    #[test]
    fn cities_go_to_whoever_holds_their_zone() {
        let mut w = siege(&city());
        rate(&mut w, "soldier", 10.0);
        // Walking into its zone, not stopping to fight it.
        w.organizations[0].formations[0].aggressive = false;
        run(&mut w, 1.0);
        assert_eq!(w.buildings[0].owner, 2);
        move_to(&mut w, 1, 0, [30.0, 10.0]);
        run(&mut w, 15.0);
        assert!(w.buildings.iter().all(|b| b.owner == 1));
        assert!(w.buildings[0].captured.is_some());
        // Told once, of the centre, not of the house that went with it.
        assert_eq!(captures(&w), [lost(0, 2, 1), captured(0, 1)]);
        // Leaving doesn't give it back.
        move_to(&mut w, 1, 0, [10.0, 10.0]);
        run(&mut w, 15.0);
        assert!(w.buildings.iter().all(|b| b.owner == 1));
    }

    #[test]
    fn an_airfield_weighs_its_planes_in_a_city_and_is_there_without_them() {
        // `buildings#occupant-weight`
        let mut w = siege(&city());
        let field = building(40, 1, w.buildings[0].position);
        w.add_buildings(&[field]);
        rate(&mut w, "fighter", 10.0);
        let b = w.buildings.len() - 1;
        let weights = |w: &World| -> Vec<f32> {
            (w.occupants(0, 15.0).into_iter())
                .filter(|&(owner, _)| owner == 1)
                .map(|(_, weight)| weight)
                .collect()
        };
        assert_eq!(weights(&w), []);
        let place = |health| crate::Berth {
            template: "fighter".into(),
            health,
            out: None,
            outside: None,
        };
        w.buildings[b].airbase.hangar = vec![place(1.0), place(0.5)];
        let each = w.template_value(&"fighter".into());
        assert_eq!(weights(&w), [1.5 * each]);
        w.buildings[b].airbase.hangar = vec![place(0.0)];
        assert_eq!(weights(&w), [0.0]);
        w.buildings[b].constructing = true;
        assert_eq!(weights(&w), []);
    }

    #[test]
    fn cities_take_members_by_id_when_they_change_hands() {
        let mut w = siege(&city()[..1]);
        rate(&mut w, "soldier", 10.0);
        // Its member 31 comes after it, and nothing has the id 99.
        w.buildings[0].members.push(99);
        w.add_buildings(&city()[1..]);
        w.organizations[0].formations[0].aggressive = false;
        move_to(&mut w, 1, 0, [30.0, 10.0]);
        run(&mut w, 15.0);
        assert!(w.buildings.iter().all(|b| b.owner == 1));
    }

    #[test]
    fn a_citys_buildings_know_its_centre() {
        let w = siege(&city());
        assert_eq!(w.city_of(1), Some(0));
        assert_eq!(w.city_of(0), None);
    }

    #[test]
    fn a_citys_buildings_are_found_from_any_of_them() {
        let [centre, house] = city();
        let bunker = building(20, 2, [10.0, 20.0]);
        let mut w = siege(&[bunker, house, centre]);
        assert_eq!(w.city_buildings(1), [2, 1]);
        assert_eq!(w.city_buildings(2), [2, 1]);
        assert_eq!(w.city_buildings(0), [0]);
        w.buildings[1].state = State::Destroyed(0.0);
        assert_eq!(w.city_buildings(2), [2]);
    }

    #[test]
    fn cities_hold_out_while_their_own_are_there() {
        let mut w = battle(
            &[1, 2],
            vec![
                soldier(vec![rifle(1.0, 30.0)]),
                soldier(vec![rifle(1.0, 30.0)]),
            ],
            at_war(),
        );
        w.add_buildings(&city());
        rate(&mut w, "soldier", 10.0);
        // Player 2's soldier inside the zone, out of the other's reach.
        w.units[1].position = [40.0, 15.0];
        put_organization(&mut w, 1, [40.0, 15.0]);
        move_to(&mut w, 1, 0, [30.0, 10.0]);
        run(&mut w, 15.0);
        assert_eq!(w.buildings[0].owner, 2);
        w.units[1].died = Some(w.time);
        w.tick();
        assert_eq!(w.buildings[0].owner, 1);
    }

    #[test]
    fn the_stronger_of_two_allies_takes_a_city() {
        // `buildings#city-ownership`: players 1 and 3 are allies, and
        // player 2, whose city it is, has nothing there.
        let holder = |weights: [f32; 2]| {
            let mut w = battle(
                &[1, 3],
                vec![
                    soldier(vec![rifle(1.0, 30.0)]),
                    soldier(vec![rifle(1.0, 30.0)]),
                ],
                at_war(),
            );
            w.add_buildings(&city());
            rate(&mut w, "soldier", 10.0);
            for (u, health) in weights.into_iter().enumerate() {
                w.units[u].position = [38.0 + 4.0 * u as f32, 15.0];
                w.units[u].health *= health;
            }
            w.holder(0, 15.0)
        };
        assert_eq!(holder([1.0, 0.5]), Some(1));
        assert_eq!(holder([0.5, 1.0]), Some(3));
        // Neither outweighs the other, so it's the first.
        assert_eq!(holder([1.0, 1.0]), Some(1));
    }

    #[test]
    fn an_empty_airfield_doesnt_hold_a_city() {
        // It's there but weighs nothing (`buildings#occupant-weight`).
        let mut w = siege(&city());
        let field = building(40, 2, w.buildings[0].position);
        w.add_buildings(&[field]);
        let b = w.buildings.len() - 1;
        w.buildings[b].airbase.hangar = vec![crate::Berth {
            template: "fighter".into(),
            health: 0.0,
            out: None,
            outside: None,
        }];
        rate(&mut w, "soldier", 10.0);
        w.units[0].position = [40.0, 15.0];
        assert_eq!(w.holder(0, 15.0), Some(1));
    }

    #[test]
    fn independent_sides_dont_take_cities() {
        let mut sides = at_war();
        sides.players[0].independent = true;
        let mut w = battle(&[1], vec![soldier(vec![rifle(1.0, 30.0)])], sides);
        w.add_buildings(&city());
        rate(&mut w, "soldier", 10.0);
        w.units[0].position = [40.0, 15.0];
        run(&mut w, 1.0);
        assert_eq!(w.buildings[0].owner, 2);
        // The same soldier takes it for a side that isn't.
        w.sides.players[0].independent = false;
        w.tick();
        assert_eq!(w.buildings[0].owner, 1);
    }

    #[test]
    fn planes_dont_take_cities() {
        let mut w = battle(&[1], vec![soldier(vec![rifle(1.0, 30.0)])], at_war());
        w.add_buildings(&city());
        rate(&mut w, "soldier", 10.0);
        w.units[0].position = [40.0, 15.0];
        let template = w.units[0].template.clone();
        w.rules.flying.insert(template.clone());
        run(&mut w, 1.0);
        assert_eq!(w.buildings[0].owner, 2);
        // The same soldier on the ground takes it.
        w.rules.flying.remove(&template);
        w.tick();
        assert_eq!(w.buildings[0].owner, 1);
    }
}
