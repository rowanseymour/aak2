//! Special operations that do damage round where they land, what they
//! leave on what they hit, and the ground they show their user meanwhile.

use tgdata::{Id, Operation, Strike, StrikeHit};

use crate::combat::{Hit, added, attenuated, caught, damage};
use crate::targets::{Thing, User};
use crate::{Piece, Target, World};

/// A strike on its way.
#[derive(Debug, Clone, PartialEq)]
pub struct Incoming {
    pub by: u32,
    pub operation: Id,
    /// The game time it lands.
    pub lands: f32,
    /// Where it lands: where what it follows was last.
    pub at: [f32; 2],
    /// What it was given on, which it follows.
    pub on: Option<Piece>,
}

/// Ground a side is shown for a while, as round where a strike is aimed.
#[derive(Debug, Clone, PartialEq)]
pub struct Watch {
    pub player: u32,
    pub at: [f32; 2],
    pub range: f32,
    /// The game time it's gone.
    pub until: f32,
}

impl World {
    /// Sends `player`'s strike on its way to `at`, or to `on` wherever it
    /// goes, and shows them the ground there meanwhile.
    pub(crate) fn launch_strike(
        &mut self,
        player: u32,
        operation: &Id,
        strike: &Strike,
        at: [f32; 2],
        on: Option<Piece>,
    ) {
        let now = self.time;
        let after = |seconds: f32| now + seconds;
        self.incoming.push(Incoming {
            by: player,
            operation: operation.clone(),
            lands: after(strike.delay),
            at,
            on,
        });
        if let Some(sight) = strike.sight {
            // Its first look comes within a second, and it goes at its last.
            let looks = sight.looks.saturating_sub(1) as f32 + self.chance();
            self.watches.push(Watch {
                player,
                at,
                range: sight.range,
                until: after(looks),
            });
        }
    }

    /// Whether `player`'s strike on `targets` can be given on, and hits,
    /// what `t` is.
    pub(crate) fn strikes(&self, player: u32, targets: &tgdata::Targets, t: Target) -> bool {
        self.fighter(t).is_some() && self.reaches(User::side(player), targets, t)
    }

    /// Whether `player`'s strike on `targets` can be given on `on`: on any
    /// member of an organization it hits.
    pub(crate) fn strikes_piece(&self, player: u32, targets: &tgdata::Targets, on: Piece) -> bool {
        match on {
            Piece::Organization(r) => (self.organizations[r].units.iter())
                .any(|&u| self.strikes(player, targets, Target::Unit(u))),
            Piece::Building(b) => self.strikes(player, targets, Target::Building(b)),
        }
    }

    /// Where `on` is now, while it's still there.
    fn whereabouts(&self, on: Piece) -> Option<[f32; 2]> {
        match on {
            Piece::Organization(r) => (!self.destroyed(r)).then(|| self.leader_position(r)),
            Piece::Building(b) => {
                let b = &self.buildings[b];
                (!b.gone()).then_some(b.position)
            }
        }
    }

    /// Lands the strikes due, adding their hits to `hits`, and follows
    /// those still on their way. One given on something that's still
    /// there but no longer fits it does nothing at all.
    pub(crate) fn land_strikes(&mut self, hits: &mut Vec<Hit>) {
        let now = self.time;
        for i in 0..self.incoming.len() {
            if let Some(at) = self.incoming[i].on.and_then(|on| self.whereabouts(on)) {
                self.incoming[i].at = at;
            }
        }
        let (due, waiting) = std::mem::take(&mut self.incoming)
            .into_iter()
            .partition(|s| s.lands <= now);
        self.incoming = waiting;
        for s in due {
            // What it's on counts only while it's still there.
            let on = s.on.filter(|&on| self.whereabouts(on).is_some());
            let strike = match self.rules.operations.get(&s.operation) {
                Some(Operation::Strike(strike)) => strike,
                Some(Operation::Enchant(e)) => {
                    let e = e.clone();
                    if on.is_none_or(|on| self.enchantable(s.by, &e, on)) {
                        hits.extend(self.take_effect(s.by, &e, s.at));
                    }
                    continue;
                }
                _ => continue,
            };
            if on.is_some_and(|on| !self.strikes_piece(s.by, &strike.targets, on)) {
                continue;
            }
            let hit = self.blast(s.by, strike, s.at, hits);
            if let Some(a) = strike.affliction.clone() {
                for u in hit {
                    let kind = a.kind.as_ref();
                    self.bestow(Thing::Unit(u), s.by, &a.property, a.seconds, kind);
                }
            }
        }
        self.watches.retain(|w| w.until > now);
    }

    /// The properties a unit holds for a time of its own.
    pub fn lasting(&self, unit: usize) -> impl Iterator<Item = &Id> {
        self.units[unit].properties.iter().map(|h| &h.property)
    }

    /// The hits `player`'s strike does landing at `at`: to everything
    /// within its area that it hits, whoever's it is. Returns the units
    /// hit.
    fn blast(&self, player: u32, strike: &Strike, at: [f32; 2], hits: &mut Vec<Hit>) -> Vec<usize> {
        let mut units = Vec::new();
        let things = self.targetable_circles();
        let fits = |t| self.strikes(player, &strike.targets, t);
        for (target, d) in caught(at, strike.area, strike.max_targets, things, fits) {
            let f = self.fighter(target).expect("targets can fight");
            let shelter = self.shelter(target);
            let ground = self.protection(target, &shelter);
            let falloff = attenuated([strike.full_within, strike.area], strike.edge_damage, d);
            let blow = self.blow(None, None, target);
            // Each effect that reaches it is a hit of its own, in the
            // order the operation lists them.
            let user = User::side(player);
            for h in &strike.hits {
                let (amount, d, additive) = match h {
                    StrikeHit::Main(d) => (damage(d, f, &ground, falloff, blow), d, false),
                    StrikeHit::Add(targets, d) if self.reaches(user, targets, target) => {
                        (added(d, f, &ground), d, true)
                    }
                    StrikeHit::Add(..) => continue,
                };
                let hit = Hit::strike(target, amount, player, Some(d.kind.clone()));
                hits.push(hit.additive(additive));
            }
            if let Target::Unit(u) = target {
                units.push(u);
            }
        }
        units
    }
}

crate::hash::digest!(Incoming {
    by,
    operation,
    lands,
    at,
    on
});

crate::hash::digest!(Watch {
    player,
    at,
    range,
    until
});

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::*;

    use tgdata::{Damage, Fighter, Lookout, Targets};

    use crate::{Command, SpecialOp};

    /// Soldiers of 1000 health of players 1, 2 and 1 at 10,10, 10,20 and
    /// 10,30, and player 1 with a strike like Carpet Bomb's: 400 explosive
    /// within 16, full within 4 and a quarter at the edge, 1200 more on
    /// buildings, landing 3 seconds after use and showing 30 round its
    /// centre for 5.
    fn bombing() -> World {
        let tough = || Fighter {
            health: 1000.0,
            ..soldier(Vec::new())
        };
        let mut w = battle(&[1, 2, 1], vec![tough(), tough(), tough()], at_war());
        for u in &mut w.units {
            u.health = 1000.0;
        }
        let explosive = |amount| Damage {
            kind: Id::from("explosive"),
            amount,
        };
        let strike = Strike {
            targets: Targets {
                required: vec![Id::from("actor")],
                excluded: vec![Id::from("air")],
            },
            area: 16.0,
            full_within: 4.0,
            edge_damage: 0.25,
            max_targets: 0,
            hits: vec![
                StrikeHit::Main(explosive(400.0)),
                StrikeHit::Add(
                    Targets {
                        required: vec![Id::from("building")],
                        excluded: Vec::new(),
                    },
                    explosive(1200.0),
                ),
            ],
            delay: 3.0,
            sight: Some(Lookout {
                range: 30.0,
                looks: 5,
            }),
            affliction: None,
        };
        let bomb = Id::from("bomb");
        (w.rules.operations).insert(bomb.clone(), Operation::Strike(Box::new(strike)));
        w.lead(1, 2000.0, None, vec![SpecialOp::new(bomb, 1800.0, 300.0)]);
        w
    }

    fn bomb(at: [f32; 2], on: Option<Piece>) -> Command {
        Command::Operate {
            operation: 0,
            at,
            on,
        }
    }

    #[test]
    fn a_strike_lands_after_its_delay_on_everything_in_its_area_whoevers() {
        let mut w = bombing();
        w.apply(1, bomb([10.0, 20.0], None)).unwrap();
        assert_eq!(w.watches.len(), 1);
        run(&mut w, 2.9);
        assert!(w.units.iter().all(|u| u.health == 1000.0));
        run(&mut w, 0.2);
        // Full at the centre; at 10 off, 1 − 0.75 × 6 ÷ 12 of it, the
        // user's own as much as the enemy's.
        let health: Vec<f32> = w.units.iter().map(|u| u.health).collect();
        assert_eq!(health, [750.0, 600.0, 750.0]);
        assert!(w.incoming.is_empty());
        // The ground round it shows for its 5 seconds from use.
        assert!(w.watches.len() == 1);
        run(&mut w, 2.0);
        assert!(w.watches.is_empty());
    }

    #[test]
    fn each_effect_of_a_strike_is_a_hit_of_its_own() {
        let mut house = building(40, 1, [30.0, 20.0]);
        house.fighter.health = 5000.0;
        let w = with_buildings(bombing(), &[house]);
        let Some(Operation::Strike(strike)) = w.rules.operations.values().next().cloned() else {
            panic!("bombing has a strike");
        };
        let mut hits = Vec::new();
        w.blast(1, &strike, [26.5, 20.0], &mut hits);
        let on = |t| {
            hits.iter()
                .filter(move |h| h.target() == t)
                .map(Hit::amount)
        };
        // The house takes the main damage, then the extra for buildings.
        let house: Vec<f32> = on(Target::Building(0)).collect();
        assert_eq!(house, [400.0, 1200.0]);
        assert!(on(Target::Unit(0)).all(|amount| amount < 1200.0));
    }

    #[test]
    fn a_strikes_effects_land_in_the_order_it_lists_them() {
        let mut house = building(40, 1, [30.0, 20.0]);
        house.fighter.health = 5000.0;
        let w = with_buildings(bombing(), &[house]);
        let Some(Operation::Strike(mut strike)) = w.rules.operations.values().next().cloned()
        else {
            panic!("bombing has a strike");
        };
        strike.hits.reverse();
        let mut hits = Vec::new();
        w.blast(1, &strike, [26.5, 20.0], &mut hits);
        let house: Vec<f32> = (hits.iter())
            .filter(|h| h.target() == Target::Building(0))
            .map(Hit::amount)
            .collect();
        assert_eq!(house, [1200.0, 400.0]);
    }

    #[test]
    fn a_strike_hits_no_more_than_its_most_targets_the_nearest_first() {
        let mut w = bombing();
        if let Some(Operation::Strike(s)) = w.rules.operations.get_mut(&Id::from("bomb")) {
            s.max_targets = 1;
        }
        w.apply(1, bomb([10.0, 22.0], None)).unwrap();
        run(&mut w, 3.1);
        let health: Vec<f32> = w.units.iter().map(|u| u.health).collect();
        assert_eq!(health, [1000.0, 600.0, 1000.0]);
    }

    #[test]
    fn buildings_take_the_extra_damage_whole_and_their_own_sides_too() {
        let mut house = building(40, 1, [30.0, 20.0]);
        house.fighter.health = 5000.0;
        let mut w = with_buildings(bombing(), &[house]);
        // 3.5 from the house's middle is within its soft shape's circle.
        w.apply(1, bomb([26.5, 20.0], None)).unwrap();
        run(&mut w, 3.1);
        assert_eq!(w.buildings[0].health, 5000.0 - 400.0 - 1200.0);
    }

    #[test]
    fn a_strike_given_on_an_organization_follows_it_to_where_it_is_last() {
        let mut w = bombing();
        let enemy = Some(Piece::Organization(1));
        w.apply(1, bomb([10.0, 20.0], enemy)).unwrap();
        w.units[1].position = [30.0, 20.0];
        run(&mut w, 3.1);
        // Landing at 30,20, it reaches neither of player 1's.
        assert_eq!(w.units[1].health, 600.0);
        assert_eq!((w.units[0].health, w.units[2].health), (1000.0, 1000.0));
    }

    #[test]
    fn a_strike_with_no_flight_lands_as_its_used_and_its_sight_shows_meanwhile() {
        let mut w = bombing();
        w.set_fog(tgdata::FogSetting::Full);
        let far = [30.0, 60.0];
        assert_ne!(w.seen(1, far), crate::Seen::Visible);
        if let Some(Operation::Strike(s)) = w.rules.operations.get_mut(&Id::from("bomb")) {
            s.delay = 0.0;
        }
        w.apply(1, bomb([10.0, 20.0], None)).unwrap();
        w.tick();
        assert_eq!(w.units[1].health, 600.0);
        // Its 5 looks show it for 4 to 5 seconds from use.
        assert_eq!(w.seen(1, [10.0, 45.0]), crate::Seen::Visible);
        run(&mut w, 3.9);
        assert_eq!(w.seen(1, [10.0, 45.0]), crate::Seen::Visible);
        run(&mut w, 1.1);
        assert_ne!(w.seen(1, [10.0, 45.0]), crate::Seen::Visible);
    }

    #[test]
    fn a_strike_neither_bombards_nor_draws_fire_nor_captures() {
        let mut fort = building(40, 2, [30.0, 20.0]);
        fort.fighter.capturable = true;
        let mut w = with_buildings(bombing(), &[fort]);
        w.apply(1, bomb([26.5, 20.0], None)).unwrap();
        run(&mut w, 3.1);
        // Brought to no health, it's left in use with 1, still theirs.
        let fort = &w.buildings[0];
        assert_eq!(
            (fort.state, fort.health, fort.owner),
            (crate::State::Standing, 1.0, 2)
        );
        let w = {
            let mut w = bombing();
            w.apply(1, bomb([10.0, 20.0], None)).unwrap();
            run(&mut w, 3.1);
            w
        };
        assert!(
            w.organizations
                .iter()
                .all(|r| r.bombarded.is_empty() && r.engaged.is_empty())
        );
    }

    #[test]
    fn radiation_hurts_each_unit_hit_each_second_for_its_time_and_isnt_renewed() {
        let mut w = bombing();
        if let Some(Operation::Strike(s)) = w.rules.operations.get_mut(&Id::from("bomb")) {
            s.affliction = Some(tgdata::Affliction {
                property: Id::from("radiation"),
                seconds: 10.0,
                kind: None,
            });
        }
        let radiation = tgdata::CombatEffect {
            periodic: vec![Damage {
                kind: Id::from("flame"),
                amount: 15.0,
            }],
            ..Default::default()
        };
        w.rules
            .combat_effects
            .insert(Id::from("radiation"), radiation);
        (w.units[1].fighter_mut().resists).insert(Id::from("flame"), 0.2);
        w.commanders.get_mut(&1).unwrap().experience = 5000.0;
        w.apply(1, bomb([10.0, 20.0], None)).unwrap();
        run(&mut w, 3.1);
        let afflicted = |w: &World| w.units.iter().filter(|u| !u.properties.is_empty()).count();
        assert_eq!(afflicted(&w), 3);
        let held = w.units[1].properties.clone();
        // A second blast doesn't renew it.
        w.commanders.get_mut(&1).unwrap().operations[0].left = 0.0;
        w.apply(1, bomb([10.0, 20.0], None)).unwrap();
        run(&mut w, 3.1);
        assert_eq!(w.units[1].properties, held);
        let health = w.units[1].health;
        run(&mut w, 10.0);
        assert_eq!(afflicted(&w), 0);
        // What it had left of 10 seconds of 15, less its fifth.
        assert!(health - w.units[1].health <= 120.0 && health > w.units[1].health);
    }

    #[test]
    fn a_strike_passes_over_what_isnt_targetable() {
        let mut w = bombing();
        w.units[1].fighter_mut().targetable = false;
        w.apply(1, bomb([10.0, 20.0], None)).unwrap();
        run(&mut w, 3.1);
        let health: Vec<f32> = w.units.iter().map(|u| u.health).collect();
        assert_eq!(health, [750.0, 1000.0, 750.0]);
    }

    #[test]
    fn a_strike_given_on_what_it_no_longer_fits_does_nothing() {
        let mut w = bombing();
        w.apply(1, bomb([10.0, 20.0], Some(Piece::Organization(1))))
            .unwrap();
        (w.units[1].fighter_mut().flags).push(Id::from("air"));
        run(&mut w, 3.1);
        assert!(w.units.iter().all(|u| u.health == 1000.0));
    }
}
