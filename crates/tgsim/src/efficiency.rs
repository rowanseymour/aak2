//! Attack efficiency: how hard a regiment hits at the moment, as a share of
//! full strength, which multiplies its members' main damage.

use tgdata::{CombatEffect, Efficiency, Id};

use crate::BEAT;
use crate::value::MULTIPLY_FLOOR;
use crate::{Target, World};

/// The efficiency `e` sets, full strength where it sets none.
fn strength(e: Efficiency) -> f32 {
    e.value().unwrap_or(1.0).max(MULTIPLY_FLOOR)
}

impl World {
    /// What the properties the organization at `r` holds itself add up to:
    /// its template's own, its side's technologies on its kind, those it
    /// holds for a time, its level's and its state's.
    fn organization_effect(&self, r: usize) -> CombatEffect {
        let organization = &self.organizations[r];
        let (owner, held) = (organization.owner, &organization.properties);
        let state = self.state(r).map(Id::from);
        let spent = self.spent_state(r).map(Id::from);
        let more = [self.level_property(r), state.as_ref(), spent.as_ref()];
        self.held_effect(
            owner,
            &organization.template,
            held,
            &[crate::targets::Thing::Organization(r)],
            more.into_iter().flatten(),
        )
    }

    /// Whether the organization at `r` is doing something the data has
    /// it keep no formation for, such as building.
    pub(crate) fn formationless(&self, r: usize) -> bool {
        (self.rules.formationless_states).contains(&Id::from(self.activity(r)))
    }

    /// What the formation the organization at `r` is in at the moment
    /// gives it: its broken formation's while it has none.
    pub(crate) fn formation_effect(&self, r: usize) -> Option<&CombatEffect> {
        let organization = &self.organizations[r];
        match organization.broken() || self.formationless(r) {
            true => self.rules.broken_effects.get(&organization.template),
            false => {
                let formation = organization
                    .formations
                    .get(organization.current_formation())?;
                let id = Id::from(formation.id.as_str());
                self.rules.formation_effects.get(&id)
            }
        }
    }

    /// The target types the formation the organization at `r` is in at
    /// the moment gives it: its broken formation's while it has none.
    pub(crate) fn formation_types(&self, r: usize) -> &[Id] {
        let organization = &self.organizations[r];
        // Formations seldom give types; spare the lookup when none do.
        if self.rules.formation_types.is_empty() && self.rules.broken_types.is_empty() {
            return &[];
        }
        let types = match organization.broken() || self.formationless(r) {
            true => self.rules.broken_types.get(&organization.template),
            false => (organization.formations)
                .get(organization.current_formation())
                .and_then(|f| self.rules.formation_types.get(&Id::from(f.id.as_str()))),
        };
        types.map_or(&[], Vec::as_slice)
    }

    /// The attack efficiency the organization at `r` eases towards: its
    /// state's if that sets one, else its formation's, or its broken
    /// formation's while it has none.
    pub fn efficiency_target(&self, r: usize) -> f32 {
        let formation = self.formation_effect(r).map(|e| e.efficiency);
        let held = self.organization_effect(r).efficiency;
        strength(held.with(formation.unwrap_or_default()))
    }

    /// The attack efficiency a hit by `from` is dealt with: a regiment's
    /// for its members, a lone unit's or a building's own properties'
    /// otherwise, and full strength for what fires no weapons of its own.
    pub(crate) fn efficiency(&self, from: Option<Target>) -> f32 {
        match from {
            Some(Target::Unit(u)) => {
                let r = self.units[u].organization;
                match self.lone(r) {
                    true => strength(self.boost(u).efficiency),
                    false => self.organizations[r].efficiency,
                }
            }
            Some(Target::Building(b)) => {
                let building = &self.buildings[b];
                if let Some(r) = building.unpacked_from.filter(|&r| !self.lone(r)) {
                    return self.organizations[r].efficiency;
                }
                // One the map stands in a regiment has no regiment in play,
                // so keeps the one the map gives it.
                let regiment = building.organization.as_ref().and_then(|o| o.efficiency);
                regiment.unwrap_or_else(|| strength(self.building_boost(b).efficiency))
            }
            None => 1.0,
        }
    }

    /// Eases each regiment's attack efficiency towards its target on its
    /// beat, a second's worth at a time. A regiment has a leader for as
    /// long as it has members, so only one that's gone holds it; one
    /// unpacked into a building still has that building.
    pub(crate) fn keep_efficiency(&mut self) {
        let [climbing, falling] = self.rules.efficiency_rates;
        let seconds = BEAT;
        for r in 0..self.organizations.len() {
            let beat = self.on_beat(r);
            let gone = self.destroyed(r) && self.organizations[r].unpacked_into.is_none();
            if !beat || self.lone(r) || gone {
                continue;
            }
            let target = self.efficiency_target(r);
            let now = self.organizations[r].efficiency;
            self.organizations[r].efficiency = match now < target {
                true => (now + climbing * seconds).min(target),
                false => (now - falling * seconds).max(target),
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::*;

    use tgdata::Id;

    use crate::Mind;

    fn desired(amount: f32) -> Efficiency {
        Efficiency {
            actual: None,
            desired: Some(amount),
        }
    }

    /// A property's effect that sets nothing but a desired efficiency.
    fn efficient(amount: f32) -> CombatEffect {
        CombatEffect {
            efficiency: desired(amount),
            ..Default::default()
        }
    }

    /// Two riflemen's regiments, each led by its one member, the first in
    /// a formation that sets 0.5.
    fn column() -> crate::World {
        let mut w = battle(
            &[1, 2],
            vec![soldier(Vec::new()), soldier(Vec::new())],
            at_war(),
        );
        let id = Id::from(w.organizations[0].formations[0].id.as_str());
        w.rules.formation_effects.insert(id, efficient(0.5));
        w
    }

    #[test]
    fn efficiency_eases_towards_its_formations_by_the_second() {
        let mut w = column();
        assert_eq!(w.efficiency_target(0), 0.5);
        run(&mut w, 10.0);
        let e = w.organizations[0].efficiency;
        assert!((e - 0.8).abs() < 1e-4, "{e}");
        run(&mut w, 30.0);
        assert!((w.organizations[0].efficiency - 0.5).abs() < 1e-4);
        w.rules.formation_effects.clear();
        run(&mut w, 10.0);
        let e = w.organizations[0].efficiency;
        assert!((e - 0.6).abs() < 1e-4, "{e}");
    }

    #[test]
    fn a_state_that_sets_efficiency_outranks_the_formation() {
        let mut w = column();
        let reforming = CombatEffect {
            efficiency: Efficiency {
                actual: Some(1.0),
                desired: None,
            },
            ..Default::default()
        };
        w.rules
            .combat_effects
            .insert(Id::from(tgdata::REFORMING), reforming);
        w.organizations[0].mind = Mind::Reforming { until: 1000.0 };
        assert_eq!(w.efficiency_target(0), 1.0);
    }

    #[test]
    fn a_regiment_resting_idle_is_at_full_strength() {
        let mut w = column();
        let resting = CombatEffect {
            efficiency: Efficiency {
                actual: Some(1.0),
                desired: None,
            },
            ..Default::default()
        };
        w.rules
            .combat_effects
            .insert(Id::from(tgdata::RESTING), resting);
        assert!(w.resting(0));
        assert_eq!(w.efficiency_target(0), 1.0);
        // Not while it's on its way somewhere.
        let to = [10.0, 30.0];
        move_to(&mut w, 1, 0, to);
        w.tick();
        assert!(!w.resting(0));
        assert_eq!(w.efficiency_target(0), 0.5);
        // Nor while it repairs or builds where it stands.
        run(&mut w, 30.0);
        assert!(w.resting(0));
        w.organizations[0].task.mending = Some(crate::Piece::Organization(1));
        assert!(!w.resting(0));
        assert_eq!(w.efficiency_target(0), 0.5);
        w.organizations[0].task.mending = None;
        // Nor while it fights.
        w.organizations[0]
            .engaged
            .push(crate::Piece::Organization(1));
        assert!(!w.resting(0));
    }

    #[test]
    fn a_broken_regiment_takes_its_broken_formations_efficiency() {
        let mut w = column();
        let template = w.organizations[0].template.clone();
        w.rules.broken_effects.insert(template, efficient(0.25));
        w.organizations[0].mind = Mind::Routing {
            to: None,
            until: 1000.0,
            retry: 1000.0,
        };
        assert_eq!(w.efficiency_target(0), 0.25);
    }

    #[test]
    fn an_exhausted_regiment_left_alone_is_at_full_strength_as_a_resting_one() {
        let mut w = column();
        let full = CombatEffect {
            efficiency: Efficiency {
                actual: Some(1.0),
                desired: None,
            },
            ..Default::default()
        };
        (w.rules.combat_effects).insert(Id::from(tgdata::RESTING), full);
        w.organizations[0].mind = Mind::Exhausted;
        assert_eq!(w.efficiency_target(0), 1.0);
        // Fighting, it goes by its formation.
        (w.organizations[0].engaged).push(crate::Piece::Organization(1));
        assert_eq!(w.efficiency_target(0), 0.5);
    }

    #[test]
    fn a_regiment_without_a_formation_takes_its_broken_formations_types() {
        let mut w = column();
        let id = Id::from(w.organizations[0].formations[0].id.as_str());
        let template = w.organizations[0].template.clone();
        w.rules
            .formation_types
            .insert(id, vec![Id::from("drilled")]);
        w.rules
            .broken_types
            .insert(template, vec![Id::from("scattered")]);
        assert_eq!(w.formation_types(0), [Id::from("drilled")]);
        let activity = Id::from(w.activity(0));
        w.rules.formationless_states.insert(activity);
        assert_eq!(w.formation_types(0), [Id::from("scattered")]);
    }

    #[test]
    fn efficiency_never_targets_below_the_floor() {
        let mut w = column();
        let id = Id::from(w.organizations[0].formations[0].id.as_str());
        w.rules.formation_effects.insert(id, efficient(0.0));
        assert_eq!(w.efficiency_target(0), MULTIPLY_FLOOR);
    }
}
