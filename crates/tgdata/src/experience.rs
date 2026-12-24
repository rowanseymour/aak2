//! What a regiment's experience is worth and the levels it earns, and what
//! the properties those levels give do in a fight.

use std::collections::HashMap;
use std::sync::Arc;

use crate::{Damage, GameData, Id, defs};
use crate::{is, listed, not_null};

/// How much experience the things that earn it gain, by their `SVars`
/// names less the `Experience` they start with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExperienceGains {
    /// A kill's, capture's or rout's gain is kept within these.
    pub gain_minimum: f32,
    pub gain_maximum: f32,
    pub kill_multiplier: f32,
    pub capture_multiplier: f32,
    pub rout_multiplier: f32,
    /// A second's engagement.
    pub engage_multiplier: f32,
    /// What a victim with no combat value counts as, when its
    /// [`Levels::fake_value`] is set.
    pub default_value: f32,
    /// Of what a thing gains, the share its side's faction gains too.
    pub faction_gain_multiplier: f32,
}

impl Default for ExperienceGains {
    /// AA's.
    fn default() -> Self {
        ExperienceGains {
            gain_minimum: 0.0,
            gain_maximum: 10.0,
            kill_multiplier: 1.0,
            capture_multiplier: 1.0,
            rout_multiplier: 1.0,
            engage_multiplier: 1.0,
            default_value: 1.0,
            faction_gain_multiplier: 1.0,
        }
    }
}

/// The levels a template's things earn with experience.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Levels {
    /// In order; a thing starts at the first.
    pub levels: Vec<Level>,
    /// Set where it stands in for a combat value it doesn't have.
    pub fake_value: Option<f32>,
}

/// One of a template's experience levels.
#[derive(Debug, Clone, PartialEq)]
pub struct Level {
    /// The experience reaching it takes.
    pub required: f32,
    /// The property it gives, as [`level_property`] names it.
    pub property: Id,
}

/// The id this project gives the property a template's `level`th
/// experience level gives, counting from 0, which the data leaves
/// unnamed.
pub fn level_property(template: &Id, level: usize) -> Id {
    Id::from(format!("{template}_level_{level}"))
}

/// What a property does to its holder's fighting.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CombatEffect {
    /// `AV`: added to each attack's main damage.
    pub attack: f32,
    /// `AV_MELEE`: added to the main damage of each attack that fires no
    /// projectile.
    pub melee: f32,
    /// `AV_RANGED`: added to the main damage of each attack that fires one.
    pub ranged: f32,
    /// `DV`: added to defense.
    pub defense: f32,
    /// `HEALTH`: added to the 1 maximum health is multiplied by.
    pub health: f32,
    /// `RECHARGE_TIME`: added to the 1 the time between attacks is divided
    /// by.
    pub recharge: f32,
    /// `PROJECTILE_ABILITY_RANGE`: added to the range of each attack that
    /// fires a projectile, as its combat value counts it.
    pub projectile_range: f32,
    /// `BOMBARD_ABILITY_RANGE`: the same for each `BOMBARD` attack.
    pub bombard_range: f32,
    /// `SPEED_MAX`: added to the 1 top speed is multiplied by.
    pub speed: f32,
    /// `ABILITY_HEAL`: added to the health each use of a repair adds.
    pub heal: f32,
    pub efficiency: Efficiency,
    /// `RESIST_DAMAGE`: added to its resistance to each damage type.
    pub resists: Vec<(Id, f32)>,
    /// `PERIODIC_DAMAGE`: taken each second, times resistance.
    pub periodic: Vec<Damage>,
    /// Extra damage each of its attacks also does to what it hits, times
    /// resistance.
    pub extra: Vec<Damage>,
    /// The enchantment types it keeps off when they come from a side not
    /// its own or an ally; `None` for every type.
    pub immune: Vec<Option<Id>>,
    /// For a technology, the properties a thing of the side needs for it
    /// to be on it.
    pub requires: Vec<Id>,
    /// `performer_cv_bias`: added to each of its holder's abilities'
    /// combat values.
    pub cv_bias: f32,
}

impl CombatEffect {
    /// The two together, as a thing holding both has them.
    pub fn with(mut self, other: &CombatEffect) -> CombatEffect {
        // Naming every field has a new one fail to build until it's added.
        let CombatEffect {
            attack,
            melee,
            ranged,
            defense,
            health,
            recharge,
            projectile_range,
            bombard_range,
            speed,
            heal,
            efficiency,
            resists,
            periodic,
            extra,
            immune,
            requires: _,
            cv_bias,
        } = other;
        self.attack += attack;
        self.melee += melee;
        self.ranged += ranged;
        self.defense += defense;
        self.health += health;
        self.recharge += recharge;
        self.projectile_range += projectile_range;
        self.bombard_range += bombard_range;
        self.speed += speed;
        self.heal += heal;
        self.efficiency = self.efficiency.with(*efficiency);
        self.resists.extend_from_slice(resists);
        self.periodic.extend_from_slice(periodic);
        self.extra.extend_from_slice(extra);
        self.immune.extend_from_slice(immune);
        self.requires.clear();
        self.cv_bias += cv_bias;
        self
    }

    /// What it adds to resistance to damage of `kind`.
    pub fn resist(&self, kind: &Id) -> f32 {
        let of = self.resists.iter().filter(|(k, _)| k == kind);
        of.map(|(_, amount)| amount).sum()
    }

    /// Whether it keeps off enchantments of type `kind`.
    pub fn immune_to(&self, kind: &Id) -> bool {
        self.immune
            .iter()
            .any(|i| i.as_ref().is_none_or(|i| i == kind))
    }
}

/// What a property sets its holder's attack efficiency to: each the
/// largest of its multipliers on that attribute, 1 plus its amount.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Efficiency {
    /// `ATTACK_EFFICIENCY_ACTUAL`, which wins over `desired`.
    pub actual: Option<f32>,
    /// `ATTACK_EFFICIENCY_DESIRED`.
    pub desired: Option<f32>,
}

impl Efficiency {
    /// The two together, as a thing holding both has them.
    pub fn with(self, other: Efficiency) -> Efficiency {
        let most = |a: Option<f32>, b: Option<f32>| match (a, b) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        Efficiency {
            actual: most(self.actual, other.actual),
            desired: most(self.desired, other.desired),
        }
    }

    /// The efficiency it sets, if it sets one.
    pub fn value(self) -> Option<f32> {
        self.actual.or(self.desired)
    }
}

pub(crate) fn combat_effect(p: &defs::Property) -> Option<CombatEffect> {
    let mut out = CombatEffect {
        cv_bias: p.performer_cv_bias,
        ..Default::default()
    };
    for m in &p.modifier {
        let amount = m.amount.unwrap_or(0.0);
        let add = is(&m.kind, "ADD");
        let multiply = is(&m.kind, "MULTIPLY");
        let most = |v: Option<f32>| Some(v.map_or(1.0 + amount, |v| v.max(1.0 + amount)));
        match () {
            _ if add && is(&m.attribute, "AV") => out.attack += amount,
            _ if add && is(&m.attribute, "AV_MELEE") => out.melee += amount,
            _ if add && is(&m.attribute, "AV_RANGED") => out.ranged += amount,
            _ if add && is(&m.attribute, "DV") => out.defense += amount,
            _ if add && is(&m.attribute, "ABILITY_HEAL") => out.heal += amount,
            _ if add && is(&m.attribute, "PROJECTILE_ABILITY_RANGE") => {
                out.projectile_range += amount;
            }
            _ if add && is(&m.attribute, "BOMBARD_ABILITY_RANGE") => out.bombard_range += amount,
            _ if multiply && is(&m.attribute, "HEALTH") => out.health += amount,
            _ if multiply && is(&m.attribute, "RECHARGE_TIME") => out.recharge += amount,
            _ if multiply && is(&m.attribute, "SPEED_MAX") => out.speed += amount,
            _ if multiply && is(&m.attribute, "ATTACK_EFFICIENCY_ACTUAL") => {
                out.efficiency.actual = most(out.efficiency.actual);
            }
            _ if multiply && is(&m.attribute, "ATTACK_EFFICIENCY_DESIRED") => {
                out.efficiency.desired = most(out.efficiency.desired);
            }
            _ if is(&m.kind, "RESIST_DAMAGE") => {
                if let Some(kind) = &m.damage_type {
                    out.resists.push((kind.clone(), amount));
                }
            }
            _ if is(&m.kind, "PERIODIC_DAMAGE") => {
                if let Some(kind) = &m.damage_type {
                    let kind = kind.clone();
                    out.periodic.push(Damage { kind, amount });
                }
            }
            _ if is(&m.kind, "ENCHANTMENT_IMMUNITY") => {
                out.immune.push(not_null(m.enchantment_type.clone()));
            }
            _ if is(&m.kind, "ABILITY_EFFECT") && is(&m.ability_type, "attack") => {
                let added = m.effect.iter().filter(|e| is(&e.kind, "ADD_DAMAGE"));
                out.extra.extend(added.filter_map(Damage::of));
            }
            _ => {}
        }
    }
    (out != CombatEffect::default()).then(|| CombatEffect {
        requires: listed(p.required_properties.as_deref()),
        ..out
    })
}

impl GameData {
    pub fn experience_gains(&self) -> ExperienceGains {
        let d = ExperienceGains::default();
        ExperienceGains {
            gain_minimum: self.svar_or(|v| v.experience_gain_minimum, d.gain_minimum),
            gain_maximum: self.svar_or(|v| v.experience_gain_maximum, d.gain_maximum),
            kill_multiplier: self.svar_or(|v| v.experience_kill_multiplier, d.kill_multiplier),
            capture_multiplier: self
                .svar_or(|v| v.experience_capture_multiplier, d.capture_multiplier),
            rout_multiplier: self.svar_or(|v| v.experience_rout_multiplier, d.rout_multiplier),
            engage_multiplier: self
                .svar_or(|v| v.experience_engage_multiplier, d.engage_multiplier),
            default_value: self.svar_or(|v| v.experience_default_value, d.default_value),
            faction_gain_multiplier: self.svar_or(
                |v| v.experience_faction_gain_multiplier,
                d.faction_gain_multiplier,
            ),
        }
    }

    /// The levels of each template with an experience component, by
    /// template id.
    pub fn experience_levels(&self) -> HashMap<Id, Levels> {
        let mut out = HashMap::new();
        for (template, component) in self.experience_components().iter() {
            let levels = (component.experience_level.iter().enumerate())
                .map(|(n, l)| Level {
                    required: l.experience_required.unwrap_or(0.0),
                    property: level_property(template, n),
                })
                .collect();
            let fake_value = component.fake_cv_value.filter(|&v| v >= 0.0);
            out.insert(template.clone(), Levels { levels, fake_value });
        }
        out
    }

    /// The names of the experience levels that have one, by the ids
    /// [`level_property`] gives their properties.
    pub fn level_names(&self) -> HashMap<Id, String> {
        let strings = self.strings();
        let mut out = HashMap::new();
        self.each_level(|id, level| {
            let name = level.property.as_ref().and_then(|p| p.name.as_deref());
            let name = crate::strings::localized(&strings, name).filter(|n| !n.is_empty());
            if let Some(name) = name {
                out.insert(id, name);
            }
        });
        out
    }

    /// Calls `f` with each template's experience levels, and the ids
    /// [`level_property`] gives their properties.
    fn each_level(&self, mut f: impl FnMut(Id, &defs::ExperienceLevel)) {
        for (template, component) in self.experience_components().iter() {
            for (n, level) in component.experience_level.iter().enumerate() {
                f(level_property(template, n), level);
            }
        }
    }

    /// Each template's experience component, read once.
    fn experience_components(&self) -> Arc<HashMap<Id, defs::ExperienceComponent>> {
        self.kept("experience_components", || {
            self.by_template(|t| t.experience_component.clone())
        })
    }

    /// The properties experience levels give, by the ids
    /// [`level_property`] gives them, for those that have one.
    pub(crate) fn level_properties(&self) -> Vec<(Id, defs::Property)> {
        let mut out = Vec::new();
        self.each_level(|id, level| {
            if let Some(p) = &level.property {
                out.push((id, p.clone()));
            }
        });
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// What each property does to its holder's fighting, for those that do
    /// anything to it, by its id: the shared ones, those abilities give, and
    /// those experience levels give.
    pub fn combat_effects(&self) -> HashMap<Id, CombatEffect> {
        self.effects_with_levels(combat_effect)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn component(text: &str) -> defs::ExperienceComponent {
        crate::tests::read(text, "ExperienceComponent")
    }

    #[test]
    fn levels_say_what_they_do_in_a_fight() {
        let c = component(
            "[ExperienceComponent]\n{\n\t[ExperienceLevel]\n\t{\n\t\texperience_required = 0\n\t}\n\
             \t[ExperienceLevel]\n\t{\n\t\texperience_required = 150\n\t\t[Property]\n\t\t{\n\
             \t\t\t[Modifier]\n\t\t\t{\n\t\t\t\ttype = ADD\n\t\t\t\tattribute = AV\n\t\t\t\tamount = 4\n\t\t\t}\n\
             \t\t\t[Modifier]\n\t\t\t{\n\t\t\t\ttype = ADD\n\t\t\t\tattribute = DV\n\t\t\t\tamount = 1\n\t\t\t}\n\
             \t\t\t[Modifier]\n\t\t\t{\n\t\t\t\ttype = MULTIPLY\n\t\t\t\tattribute = HEALTH\n\t\t\t\tamount = 0.05\n\t\t\t}\n\
             \t\t}\n\t}\n}\n",
        );
        let required: Vec<_> = (c.experience_level.iter())
            .map(|l| l.experience_required)
            .collect();
        assert_eq!(required, [Some(0.0), Some(150.0)]);
        assert!(c.experience_level[0].property.is_none());
        let regular = c.experience_level[1].property.as_ref().unwrap();
        let effect = CombatEffect {
            attack: 4.0,
            defense: 1.0,
            health: 0.05,
            ..Default::default()
        };
        assert_eq!(combat_effect(regular), Some(effect));
    }

    #[test]
    fn properties_say_how_they_raise_attacks_and_set_efficiency() {
        let parsed = tgi::parse(
            "[Property]\n{\n\t[Modifier]\n\t{\n\t\ttype = ADD\n\t\tattribute = AV_MELEE\n\t\tamount = 2\n\t}\n\
             \t[Modifier]\n\t{\n\t\ttype = MULTIPLY\n\t\tattribute = RECHARGE_TIME\n\t\tamount = 0.5\n\t}\n\
             \t[Modifier]\n\t{\n\t\ttype = MULTIPLY\n\t\tattribute = ATTACK_EFFICIENCY_DESIRED\n\t\tamount = -.5\n\t}\n\
             \t[Modifier]\n\t{\n\t\ttype = MULTIPLY\n\t\tattribute = ATTACK_EFFICIENCY_DESIRED\n\t\tamount = -.25\n\t}\n}\n",
        );
        let block = parsed.root.blocks_of("Property").next().unwrap();
        let p: defs::Property = tgi::from_block(block).unwrap();
        let effect = combat_effect(&p).unwrap();
        assert_eq!(
            (effect.melee, effect.ranged, effect.recharge),
            (2.0, 0.0, 0.5)
        );
        // The largest counts, not their sum.
        assert_eq!(effect.efficiency.desired, Some(0.75));
        assert_eq!(effect.efficiency.value(), Some(0.75));
        let actual = Efficiency {
            actual: Some(1.0),
            desired: None,
        };
        assert_eq!(effect.efficiency.with(actual).value(), Some(1.0));
    }

    #[test]
    fn a_property_with_only_a_combat_value_bias_still_has_an_effect() {
        let parsed = tgi::parse("[Property]\n{\n\tperformer_cv_bias = 3\n}\n");
        let block = parsed.root.blocks_of("Property").next().unwrap();
        let p: defs::Property = tgi::from_block(block).unwrap();
        assert_eq!(combat_effect(&p).map(|e| e.cv_bias), Some(3.0));
    }
}
