//! Combat value: a single number for how strong a thing is in a fight,
//! measured against the average of the templates loaded.

use std::collections::{HashMap, HashSet};

use tgdata::{CombatAbility, CombatEffect, CombatProfile, CombatValueRules, Id};

use crate::{Piece, Target, World};

/// What combat values are measured against: trimmed means over every
/// template that can be hurt, can move and has an ability.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CombatMeans {
    /// The mean base damage of an attack.
    pub attack: f32,
    pub defense: f32,
    pub speed: f32,
    pub health: f32,
}

impl CombatMeans {
    /// The means of `profiles`, heroes aside.
    pub fn of(
        profiles: &HashMap<Id, CombatProfile>,
        rules: &CombatValueRules,
        heroes: &HashSet<Id>,
    ) -> CombatMeans {
        let counted: Vec<&CombatProfile> = (profiles.iter())
            .filter(|(id, p)| !heroes.contains(id) && p.speed.is_some() && !p.abilities.is_empty())
            .map(|(_, p)| p)
            .collect();
        let discard = rules.mean_values_discard_percent;
        let mean = |of: fn(&CombatProfile) -> f32| {
            trimmed(counted.iter().map(|p| of(p)).collect(), discard)
        };
        // Each attack is its own entry, those left out of values among them.
        let attacks = counted.iter().flat_map(|p| &p.abilities);
        let damages = attacks.map(|a| a.damage).filter(|&d| d > 0.0);
        CombatMeans {
            attack: trimmed(damages.collect(), discard),
            defense: mean(|p| p.defense),
            speed: mean(|p| p.speed.unwrap_or(0.0)),
            health: mean(|p| p.health),
        }
    }

    /// Mean attack less mean defense.
    pub fn offense(&self) -> f32 {
        self.attack - self.defense
    }

    /// How long the average thing lasts against the average attack.
    pub fn lifetime(&self) -> f32 {
        self.health / self.offense()
    }
}

/// The mean of `values` less the lowest and highest `discard` of them,
/// rounded down to whole values; 0 for none.
fn trimmed(mut values: Vec<f32>, discard: f32) -> f32 {
    values.sort_by(f32::total_cmp);
    let cut = (values.len() as f32 * discard) as usize;
    let kept = values
        .get(cut..values.len().saturating_sub(cut))
        .unwrap_or(&[]);
    match kept.is_empty() {
        true => 0.0,
        false => kept.iter().sum::<f32>() / kept.len() as f32,
    }
}

/// The combat value of something with `profile`'s figures and what
/// `boost` adds to them, which `holds` the properties it says it does, in
/// a match whose ticks last `step` seconds.
pub(crate) fn combat_value(
    profile: &CombatProfile,
    boost: &CombatEffect,
    holds: &dyn Fn(&Id) -> bool,
    rules: &CombatValueRules,
    means: &CombatMeans,
    step: f32,
) -> f32 {
    let health = profile.health * (1.0 + boost.health).max(MULTIPLY_FLOOR);
    let defense = crate::combat::defended(profile.defense, boost.defense, rules.clamp_add);
    let movement = match profile.speed {
        None => FIXED_MOVEMENT,
        Some(speed) => {
            let speed = speed * (1.0 + boost.speed).max(MULTIPLY_FLOOR);
            let m = 1.0 + (speed / means.speed - 1.0) * rules.movement_weight;
            match m > 0.0 {
                true => m,
                false => rules.movement_default,
            }
        }
    };
    let rate = (1.0 + boost.recharge).max(MULTIPLY_FLOOR);
    let value = |a: &CombatAbility| {
        let range = boosted_range(a.range, a.projectile, a.bombard, boost);
        let cycle = a.played.max(a.recharge / rate);
        let offense = match a.damage > 0.0 {
            true => {
                let reach = if a.projectile {
                    boost.ranged
                } else {
                    boost.melee
                };
                let damage =
                    crate::combat::raised(a.damage, [reach, boost.attack], rules.clamp_add);
                let damage = (damage - means.defense).max(rules.damage_minimum);
                damage / cycle.max(step)
                    * libm::powf(range.max(0.0), rules.range_power)
                    * libm::powf(1.0 + a.area / 2.0, rules.area_power)
            }
            false => 0.0,
        };
        let mean_offense = means.offense();
        let offense_factor = mean_offense + (offense - mean_offense) * rules.offense_weight;
        // Nothing floors what it takes: defense at the mean attack makes it
        // last for ever, and past it, negative, which leaves the ability
        // worth little or less than nothing.
        let taken = means.attack - defense;
        let ratio = match (health > 0.0, taken != 0.0) {
            (false, _) => 0.0,
            (true, true) => health / taken / means.lifetime(),
            (true, false) => return f32::INFINITY,
        };
        let weight = match range >= rules.ranged_minimum && ratio < 1.0 {
            true => rules.defense_weight_ranged,
            false => rules.defense_weight,
        };
        let defense_factor = 1.0 + (ratio - 1.0) * weight;
        defense_factor * offense_factor * movement + boost.cv_bias + profile.bias
    };
    // What it can't use yet counts for nothing.
    let usable = |a: &&CombatAbility| a.requires.iter().all(holds);
    let counted = (profile.abilities.iter())
        .filter(|a| !a.ignored)
        .filter(usable);
    let best = counted.map(value).fold(0.0, f32::max);
    best.max(0.0)
}

/// What an infinite combat value counts for wherever values are summed,
/// scaled, divided or set against each other: still above any real one,
/// but leaving room to add many up or multiply two, and making no NaN of
/// infinity less infinity, infinity over infinity or nothing times
/// infinity.
pub(crate) const VALUE_MOST: f32 = 1e15;

/// The least a multiplier leaves of what it multiplies.
pub(crate) const MULTIPLY_FLOOR: f32 = 0.05;

/// The movement factor of something that can't move.
const FIXED_MOVEMENT: f32 = 0.8;

impl World {
    /// A template's combat value, an infinite one counted as
    /// [`VALUE_MOST`].
    fn value_of(&self, template: &Id, boost: &CombatEffect, holds: &dyn Fn(&Id) -> bool) -> f32 {
        let rules = &self.rules;
        let (value_rules, means) = (&rules.combat_value_rules, &rules.combat_means);
        match rules.combat_profiles.get(template) {
            Some(p) => {
                combat_value(p, boost, holds, value_rules, means, rules.tick).min(VALUE_MOST)
            }
            None => 0.0,
        }
    }

    /// A template's own combat value, with nothing added to it: every
    /// ability it lists counts, whatever it requires.
    pub fn template_value(&self, template: &Id) -> f32 {
        self.value_of(template, &CombatEffect::default(), &|_| true)
    }

    /// The unit at `u`'s combat value, with what its properties add.
    pub fn unit_value(&self, u: usize) -> f32 {
        let boost = self.boost(u);
        let holds = |p: &Id| self.unit_holds(u, p);
        self.value_of(&self.units[u].template, &boost, &holds)
    }

    /// A target's own combat value.
    pub fn target_value(&self, t: Target) -> f32 {
        match t {
            Target::Unit(u) => self.unit_value(u),
            Target::Building(b) => {
                let building = &self.buildings[b];
                let boost = self.building_boost(b);
                let holds = |p: &Id| {
                    self.qualifies(&building.template, std::slice::from_ref(p))
                        || self.holds(building.owner, p)
                        || building.properties.iter().any(|h| &h.property == p)
                };
                self.value_of(&building.template, &boost, &holds)
            }
        }
    }

    /// The organization at `r`'s full combat value: its present members'
    /// and, for each empty place, its template's.
    pub fn full_value(&self, r: usize) -> f32 {
        let present = |u: usize| self.units[u].alive() && !self.units[u].awaited;
        (self.organizations[r].units.iter())
            .map(|&u| match present(u) {
                true => self.unit_value(u),
                false => self.template_value(&self.units[u].template),
            })
            .sum()
    }

    /// The organization at `r`'s current combat value: each present
    /// member's own × its share of health.
    pub fn current_value(&self, r: usize) -> f32 {
        (self.survivors(r))
            .map(|u| self.unit_value(u) * self.health_share(Target::Unit(u)).unwrap_or(1.0))
            .sum()
    }

    /// A piece's combat value, as experience compares it: an
    /// organization's full value, a building's own.
    pub(crate) fn piece_value(&self, p: Piece) -> f32 {
        match p {
            Piece::Organization(r) => self.full_value(r),
            Piece::Building(b) => self.template_value(&self.buildings[b].template),
        }
    }
}

/// How far a weapon reaching `range` reaches with `boost`, which adds to
/// those that fire projectiles or bombard.
pub(crate) fn boosted_range(
    range: f32,
    projectile: bool,
    bombard: bool,
    boost: &CombatEffect,
) -> f32 {
    range
        + if projectile {
            boost.projectile_range
        } else {
            0.0
        }
        + if bombard { boost.bombard_range } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> CombatValueRules {
        CombatValueRules::default()
    }

    /// [`super::combat_value`] at the usual tick.
    fn combat_value(
        profile: &CombatProfile,
        boost: &CombatEffect,
        holds: &dyn Fn(&Id) -> bool,
        rules: &CombatValueRules,
        means: &CombatMeans,
    ) -> f32 {
        super::combat_value(profile, boost, holds, rules, means, crate::TICK)
    }

    fn rifleman(damage: f32) -> CombatProfile {
        CombatProfile {
            health: 100.0,
            defense: 1.0,
            speed: Some(2.0),
            abilities: vec![CombatAbility {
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
        }
    }

    #[test]
    fn means_leave_out_the_weakest_and_strongest_fifth() {
        let mut profiles = HashMap::new();
        for (i, damage) in [1.0, 10.0, 10.0, 100.0].into_iter().enumerate() {
            profiles.insert(Id::from(format!("t{i}")), rifleman(damage));
        }
        // An unarmed one counts for all but the attack, and a second
        // attack is an entry of its own.
        profiles.insert("unarmed".into(), rifleman(0.0));
        let mut twice = rifleman(10.0);
        twice.abilities.push(twice.abilities[0].clone());
        twice.abilities[1].ignored = true;
        profiles.insert("twice".into(), twice);
        // Unmoving ones, those with no abilities and heroes count for
        // nothing.
        let mut idle = rifleman(1000.0);
        idle.abilities.clear();
        profiles.insert("idle".into(), idle);
        let mut fixed = rifleman(1000.0);
        fixed.speed = None;
        profiles.insert("fixed".into(), fixed);
        profiles.insert("hero".into(), rifleman(1000.0));
        let heroes = HashSet::from([Id::from("hero")]);
        let means = CombatMeans::of(&profiles, &rules(), &heroes);
        assert_eq!(means.attack, 10.0);
        assert_eq!(
            (means.defense, means.speed, means.health),
            (1.0, 2.0, 100.0)
        );
        assert_eq!(trimmed(Vec::new(), 0.2), 0.0);
    }

    #[test]
    fn faster_fire_and_longer_range_count_only_for_their_attacks() {
        let means = CombatMeans {
            attack: 10.0,
            defense: 1.0,
            speed: 2.0,
            health: 100.0,
        };
        let rules = rules();
        let value = |profile: &CombatProfile, boost: &CombatEffect| {
            combat_value(profile, boost, &|_| true, &rules, &means)
        };
        let plain = rifleman(10.0);
        let none = CombatEffect::default();
        let faster = CombatEffect {
            recharge: 1.0,
            ..Default::default()
        };
        assert!(value(&plain, &faster) > value(&plain, &none));
        let longer = CombatEffect {
            projectile_range: 8.0,
            melee: 3.0,
            ..Default::default()
        };
        // A rifle that fires no projectile gains the melee bonus only.
        let melee = CombatEffect {
            melee: 3.0,
            ..Default::default()
        };
        assert_eq!(value(&plain, &longer), value(&plain, &melee));
        let mut shooter = rifleman(10.0);
        shooter.abilities[0].projectile = true;
        let ranged = CombatEffect {
            projectile_range: 8.0,
            ..Default::default()
        };
        assert!(value(&shooter, &ranged) > value(&shooter, &none));
    }

    #[test]
    fn the_average_thing_is_worth_the_mean_offense() {
        let means = CombatMeans {
            attack: 10.0,
            defense: 1.0,
            speed: 2.0,
            health: 100.0,
        };
        let rules = rules();
        let none = CombatEffect::default();
        // An attack doing 9 more than defense every 2 seconds at range 12.
        let offense = 9.0 / 2.0 * libm::powf(12.0, 0.15);
        let factor = 9.0 + (offense - 9.0) * 0.5;
        let value = |profile: &CombatProfile, boost: &CombatEffect| {
            combat_value(profile, boost, &|_| true, &rules, &means)
        };
        let average = value(&rifleman(10.0), &none);
        assert!((average - factor).abs() < 1e-4, "{average}");
        // More attack and defense and health are worth more.
        let boost = CombatEffect {
            attack: 4.0,
            defense: 1.0,
            health: 0.05,
            ..Default::default()
        };
        let regular = value(&rifleman(10.0), &boost);
        assert!(regular > average);
        // Standing still is worth 0.8 of moving at the mean speed.
        let mut fixed = rifleman(10.0);
        fixed.speed = None;
        let fixed = value(&fixed, &none);
        assert!((fixed - average * 0.8).abs() < 1e-4);
        // Nothing to do is worth nothing.
        let mut idle = rifleman(10.0);
        idle.abilities[0].ignored = true;
        assert_eq!(value(&idle, &none), 0.0);
    }

    #[test]
    fn defense_at_the_mean_attack_is_worth_everything_and_past_it_little_or_nothing() {
        let means = CombatMeans {
            attack: 10.0,
            defense: 1.0,
            speed: 2.0,
            health: 100.0,
        };
        let rules = CombatValueRules {
            damage_minimum: 1.0,
            ..rules()
        };
        let value = |defense: f32| {
            let profile = CombatProfile {
                defense,
                ..rifleman(10.0)
            };
            combat_value(
                &profile,
                &CombatEffect::default(),
                &|_| true,
                &rules,
                &means,
            )
        };
        // Taking less than the least damage still lasts longer.
        assert!(value(9.5) > value(9.0));
        assert_eq!(value(10.0), f32::INFINITY);
        // Just past it the ratio is far below 1 − 1 ÷ weight, so the
        // ability's worth less than nothing and doesn't count...
        assert_eq!(value(10.5), 0.0);
        // ...while far past it the ratio is just below 0, leaving a small
        // positive defense factor.
        let far = value(1010.0);
        assert!(far > 0.0 && far < value(9.0), "{far}");
    }

    #[test]
    fn lowered_defense_counts_no_lower_than_one() {
        let means = CombatMeans {
            attack: 10.0,
            defense: 1.0,
            speed: 2.0,
            health: 100.0,
        };
        let rules = rules();
        let value = |defense: f32, dv: f32| {
            let profile = CombatProfile {
                defense,
                ..rifleman(10.0)
            };
            let boost = CombatEffect {
                defense: dv,
                ..Default::default()
            };
            combat_value(&profile, &boost, &|_| true, &rules, &means)
        };
        assert_eq!(value(4.0, -10.0), value(1.0, 0.0));
        assert_eq!(value(0.5, -10.0), value(0.5, 0.0));
    }

    #[test]
    fn faster_is_worth_more_and_locked_abilities_nothing() {
        let means = CombatMeans {
            attack: 10.0,
            defense: 1.0,
            speed: 2.0,
            health: 100.0,
        };
        let rules = rules();
        let none = CombatEffect::default();
        let value = |profile: &CombatProfile, boost: &CombatEffect, holds: &dyn Fn(&Id) -> bool| {
            combat_value(profile, boost, holds, &rules, &means)
        };
        let all = |_: &Id| true;
        let plain = value(&rifleman(10.0), &none, &all);
        // Half as fast again is a tenth more, at a movement weight of 0.2.
        let faster = CombatEffect {
            speed: 0.5,
            ..Default::default()
        };
        let quick = value(&rifleman(10.0), &faster, &all);
        assert!((quick - plain * 1.1).abs() < 1e-4, "{quick} {plain}");
        // A grenade needing what it hasn't researched doesn't count.
        let mut grenadier = rifleman(10.0);
        let mut grenade = grenadier.abilities[0].clone();
        (grenade.damage, grenade.requires) = (50.0, vec![Id::from("tech_rifle_grenade")]);
        grenadier.abilities.push(grenade);
        assert_eq!(value(&grenadier, &none, &|_| false), plain);
        assert!(value(&grenadier, &none, &all) > plain);
    }
    #[test]
    fn biases_add_to_each_abilitys_value() {
        let means = CombatMeans {
            attack: 10.0,
            defense: 1.0,
            speed: 2.0,
            health: 100.0,
        };
        let rules = rules();
        let all = |_: &Id| true;
        let plain = combat_value(
            &rifleman(10.0),
            &CombatEffect::default(),
            &all,
            &rules,
            &means,
        );
        let biased = CombatProfile {
            bias: 2.0,
            ..rifleman(10.0)
        };
        let held = CombatEffect {
            cv_bias: 0.5,
            ..Default::default()
        };
        let value = combat_value(&biased, &held, &all, &rules, &means);
        assert!((value - (plain + 2.5)).abs() < 1e-4, "{value} {plain}");
        // Biased below nothing, it counts for nothing.
        let sunk = CombatProfile {
            bias: -plain - 1.0,
            ..rifleman(10.0)
        };
        assert_eq!(
            combat_value(&sunk, &CombatEffect::default(), &all, &rules, &means),
            0.0
        );
    }

    #[test]
    fn a_templates_value_counts_every_ability_whatever_it_requires() {
        use crate::testing::{building, rate, siege};
        let mut w = siege(&[building(20, 2, [10.0, 25.0])]);
        rate(&mut w, "house", 10.0);
        let plain = w.template_value(&Id::from("house"));
        let profile = w.rules.combat_profiles.get_mut(&Id::from("house")).unwrap();
        let mut gun = profile.abilities[0].clone();
        (gun.damage, gun.requires) = (50.0, vec![Id::from("heavy_guns")]);
        profile.abilities.push(gun);
        // Unresearched, the gun still counts for the template, and for the
        // building as experience weighs it.
        let gunned = w.template_value(&Id::from("house"));
        assert!(gunned > plain);
        assert_eq!(w.piece_value(Piece::Building(0)), gunned);
        assert_eq!(w.target_value(Target::Building(0)), plain);
    }

    #[test]
    fn locked_abilities_count_once_the_side_or_the_building_holds_them() {
        use crate::testing::{building, rate, siege};
        let mut w = siege(&[building(20, 2, [10.0, 25.0])]);
        rate(&mut w, "house", 10.0);
        let plain = w.template_value(&Id::from("house"));
        let profile = w.rules.combat_profiles.get_mut(&Id::from("house")).unwrap();
        let mut gun = profile.abilities[0].clone();
        (gun.damage, gun.requires) = (50.0, vec![Id::from("heavy_guns")]);
        profile.abilities.push(gun);
        let house = Target::Building(0);
        assert_eq!(w.target_value(house), plain);
        // Researched by its side.
        w.grant(2, Id::from("heavy_guns"));
        assert!(w.target_value(house) > plain);
        // Or held by the building for a time.
        w.technologies.clear();
        w.buildings[0].properties.push(crate::Held {
            property: Id::from("heavy_guns"),
            until: f32::INFINITY,
            by: None,
        });
        assert!(w.target_value(house) > plain);
    }
}
