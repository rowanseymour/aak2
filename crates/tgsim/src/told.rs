//! Things told to use one of their abilities on another, once, as
//! [`Command::Ability`](crate::Command::Ability) tells them.

use tgdata::Id;

use crate::combat::Fired;
use crate::combat::recharged;
use crate::targets::Thing;
use crate::{Target, World};

/// A use a thing has been told to make, waiting for its turret to point
/// at the target.
#[derive(Debug, Clone, PartialEq)]
pub struct Told {
    pub by: Target,
    /// By index into its fighter's weapons.
    pub weapon: usize,
    pub target: Target,
    /// Where the target stood when the thing was told, where the shot
    /// goes should the target leave the map meanwhile.
    pub at: [f32; 2],
}

impl World {
    /// Tells the thing with the map id `thing` to stop and use the
    /// `[PerformerComponent]` ability whose definition is `ability` on the
    /// thing with the id `target`, unless it can't right now: nothing
    /// moves it closer or waits. Nothing happens at all where either id
    /// names nothing, `ability` names no ability definition, or the thing
    /// has no `[PerformerComponent]`.
    pub(crate) fn tell_ability(&mut self, thing: u32, ability: &Id, target: u32) {
        // A lone unit has its organization's id.
        let fighting = |t: Thing| match t {
            Thing::Unit(u) => Some(Target::Unit(u)),
            Thing::Building(b) => Some(Target::Building(b)),
            Thing::Organization(r) if self.lone(r) => {
                Some(Target::Unit(self.organizations[r].units[0]))
            }
            Thing::Organization(_) | Thing::Prop(_) => None,
        };
        let refused = |why: &str| log::debug!("{thing} won't use {ability} on {target}: {why}");
        let (Some(by), Some(on)) = (self.by_id(thing), self.by_id(target)) else {
            return refused("no such thing");
        };
        if !self.rules.ability_definitions.contains(ability) {
            return refused("no such ability");
        }
        let performer = |s: &Target| self.fighter(*s).is_some_and(|f| f.performer);
        let Some(s) = fighting(by).filter(performer) else {
            return refused("it performs nothing");
        };
        let t = fighting(on);
        // Before the stop, so that a walk back to its place that the stop
        // sets off on drops the use as any setting off does.
        if let Target::Unit(u) = s {
            self.units[u].told = true;
        }
        self.stop_thing(s);
        let Some(t) = t else {
            return refused("it can't be a target");
        };
        let named = (self.weapons(s).iter())
            .position(|w| w.performed && w.definition.as_ref() == Some(ability));
        let Some(w) = named else {
            return refused("it hasn't that ability");
        };
        match self.may_use_told(s, w, t) {
            Err(why) => refused(why),
            Ok(()) => {
                if let Target::Unit(u) = s {
                    self.hold_flight(u);
                }
                let at = self.position(t);
                // A building's use the stop left alone gives way to this.
                self.told.retain(|x| x.by != s);
                self.told.push(Told {
                    by: s,
                    weapon: w,
                    target: t,
                    at,
                });
            }
        }
    }

    /// Stops `s` as a trigger's Stop would: a unit's regiment, and the
    /// unit's use under way, unless it's still playing its landing. A
    /// building has nothing to stop.
    fn stop_thing(&mut self, s: Target) {
        if let Target::Unit(u) = s {
            if self.time >= self.units[u].summoning_till {
                self.told.retain(|x| x.by != s);
                self.units[u].drop_use();
            }
            self.stop_by_trigger(self.units[u].organization);
        }
    }

    /// Whether `s` may use its weapon `w` on `t` now: it has it, `t` is
    /// what it fires on, in range and in its turret's arc, and it's
    /// recharged.
    fn may_use_told(&self, s: Target, w: usize, t: Target) -> Result<(), &'static str> {
        let weapon = &self.fighter(s).ok_or("it's gone")?.weapons[w];
        let reach = tgdata::Weapon {
            range: self.told_range(s, w),
            ..weapon.clone()
        };
        let has = match s {
            // Routing or still under its parachute, a unit fires all the
            // same.
            Target::Unit(u) => self.has(u, weapon),
            Target::Building(b) => {
                !self.buildings[b].constructing
                    && (weapon.choice.requires.iter()).all(|p| self.building_holds(b, p))
            }
        };
        let checks = [
            (has, "it may not use it"),
            (self.fighter(t).is_some(), "the target's gone"),
            (
                self.can_target(s, weapon, t),
                "it doesn't fire on the target",
            ),
            (!self.immune_to(s, weapon, t), "the target's immune to it"),
            (self.can_hit(s, &reach, t), "the target's out of range"),
            (
                self.in_arc(s, weapon, t),
                "the target's out of its turret's arc",
            ),
            (self.told_ready(s, w), "it's recharging"),
            (self.can_pay(s, weapon), "it can't pay for it"),
        ];
        match checks.into_iter().find(|(ok, _)| !ok) {
            Some((_, why)) => Err(why),
            None => Ok(()),
        }
    }

    /// Whether `t` keeps off every effect of `s`'s `weapon`: each gives a
    /// property of a type `t` is immune to.
    fn immune_to(&self, s: Target, weapon: &tgdata::Weapon, t: Target) -> bool {
        let owner = self.owner(s);
        let kept_off = |hit: &tgdata::WeaponHit| match &hit.does {
            tgdata::Does::Give { property, .. } => {
                let kind = self.rules.enchantment_types.get(property);
                self.keeps_off(owner, kind, t.into())
            }
            _ => false,
        };
        !weapon.hits.is_empty() && weapon.hits.iter().all(kept_off)
    }

    /// The sortie the plane `s` is flying, whose mana pays its weapons.
    pub(crate) fn sortie_of(&self, s: Target) -> Option<usize> {
        let Target::Unit(u) = s else {
            return None;
        };
        (self.sorties.iter()).position(|x| x.plane == Some(u) && !x.stage.over())
    }

    /// Whether `s` can pay for a use of `weapon`: only a plane on a sortie
    /// pays, from the sortie's mana.
    fn can_pay(&self, s: Target, weapon: &tgdata::Weapon) -> bool {
        self.sortie_of(s)
            .is_none_or(|x| self.sorties[x].mana >= weapon.mana_cost)
    }

    /// Whether `s`'s weapon `w` has recharged.
    fn told_ready(&self, s: Target, w: usize) -> bool {
        let (fired_ago, weapon) = match s {
            Target::Unit(u) => {
                let unit = &self.units[u];
                let fighter = unit.fighter.as_ref().expect("told units fight");
                (unit.fired_ago[w], &fighter.weapons[w])
            }
            Target::Building(b) => {
                let b = &self.buildings[b];
                (b.fired_ago[w], &b.fighter.weapons[w])
            }
        };
        fired_ago.is_infinite() || recharged(fired_ago, self.fire_rate(s), weapon.recharge)
    }

    /// Carries on with each use things have been told to make: turning a
    /// turret, or a unit without one, to the target, then the one shot,
    /// as [`World::shot_at`] finds it can go off. A turret stops turning
    /// once the target's gone.
    pub(crate) fn told_uses(&mut self, fired: &mut Fired) {
        for told in std::mem::take(&mut self.told) {
            let (s, w, t) = (told.by, told.weapon, told.target);
            let usable = match s {
                Target::Unit(u) => {
                    let unit = &self.units[u];
                    unit.alive() && unit.told
                }
                Target::Building(b) => !self.buildings[b].gone(),
            };
            // A thing that's fired that weapon since it was told has
            // used it.
            if !usable || !self.told_ready(s, w) {
                continue;
            }
            let pointing = match s {
                _ if self.fighter(t).is_none() => true,
                Target::Unit(u) => self.turn_to_use(u, w, self.position(t)),
                Target::Building(b) => self.turn_told(b, w, self.position(t)),
            };
            if !pointing {
                self.told.push(told);
                continue;
            }
            let range = self.told_range(s, w);
            let weapon = &self.weapons(s)[w];
            let Some(aimed) = self.shot_at(s, weapon, range, t, told.at) else {
                if let Target::Unit(u) = s {
                    let weapon = weapon.clone();
                    self.play_out(u, &weapon);
                }
                continue;
            };
            let (bombard, cost) = (weapon.bombard, weapon.mana_cost);
            match self.sortie_of(s) {
                Some(x) if self.sorties[x].mana < cost => continue,
                Some(x) => self.sorties[x].mana -= cost,
                None => {}
            }
            match s {
                Target::Unit(u) => {
                    self.units[u].shot_at = Some(crate::ShotAt::Thing(t));
                    self.fire_as(u, w, aimed, bombard, fired)
                }
                Target::Building(b) => {
                    self.buildings[b].shot_at = Some(crate::ShotAt::Thing(t));
                    self.building_fire(b, w, aimed, bombard, fired)
                }
            }
        }
    }

    /// Turns the turret building `b`'s weapon `w` is on toward `at`,
    /// returning whether it points there.
    fn turn_told(&mut self, b: usize, w: usize, at: [f32; 2]) -> bool {
        let step = self.step();
        let building = &self.buildings[b];
        let Some(i) = building.fighter.weapons[w].aimed_by else {
            return true;
        };
        let turret = building.fighter.turrets[i].clone();
        let yaw = building.yaw_to(&turret, at);
        let aim = &mut self.buildings[b].turrets[i];
        aim.idle = 0.0;
        yaw.is_none_or(|yaw| aim.turn(&turret, yaw, step))
    }

    /// How far `s`'s weapon `w` reaches, lengthened as any of its shots'.
    fn told_range(&self, s: Target, w: usize) -> f32 {
        match s {
            Target::Unit(u) => self.ranges(u)[w],
            Target::Building(_) => self.weapons(s)[w].range,
        }
    }
}

#[cfg(test)]
mod tests;
