//! Weapons: what they fire on, turrets, projectiles and the damage they
//! do.

use std::collections::BTreeMap;

use data::{
    CombatEffect, Damage, Does, Fighter, Id, Shape, TerrainEffect, Turret, Weapon, WeaponHit,
};
use map::Obstacle;

use crate::abilities::Rating;
use crate::astray::Errand;
use crate::summons::Cast;
use crate::value::MULTIPLY_FLOOR;
use crate::{
    Attack, Footing, LANDINGS_KEPT, Landing, Order, Piece, Projectile, Relation, State, Target,
    TurretAim, Use, World, ahead, bounding_radius, distance, heading, targets::User, wrap,
};

/// The most seconds a unit waiting to use an ability goes before deciding
/// again.
pub(crate) const WAIT_SECONDS: f32 = 0.6;

impl TurretAim {
    /// Turns toward `yaw` by up to `seconds`' worth of `turret`'s turn
    /// rate, the short way round, returning whether it got there.
    pub(crate) fn turn(&mut self, turret: &Turret, yaw: f32, seconds: f32) -> bool {
        let step = turret.turn_rate * seconds;
        let left = wrap(yaw - self.yaw);
        if left.abs() <= step {
            self.yaw = wrap(yaw);
            return true;
        }
        self.yaw = wrap(self.yaw + step.copysign(left));
        false
    }
}

/// Puts what's been hurt under siege until at least `until`.
pub(crate) fn besiege(besieged: &mut Option<f32>, until: f32) {
    *besieged = Some(besieged.map_or(until, |u| u.max(until)));
}

/// A hit an enemy dealt something, as it's remembered for crediting the
/// kill.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Struck {
    /// What fired it, unless it was a special operation's.
    pub from: Option<Target>,
    /// The side that dealt it.
    pub by: u32,
    /// The game time it landed.
    pub at: f32,
    /// Its main damage's [`data::Death::filter`].
    pub filter: i32,
    /// The health it took.
    pub damage: f32,
    /// How the use that dealt it was started.
    pub used: UseKind,
}

crate::hash::digest!(Struck {
    from,
    by,
    at,
    filter,
    damage,
    used
});

/// How the use of an ability that makes a hit was started, which decides
/// what the hit sets off: only an attack's makes what it hits fight back
/// or takes a building, and only a bombardment's counts against supply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UseKind {
    /// A thing's ordinary use of its weapons.
    #[default]
    Attack,
    /// What a thing fires because of what befell it, such as its on-death
    /// ability.
    Reaction,
    /// A shot started as bombardment, or a side's special operation.
    Bombardment,
}

crate::hash::digest_fieldless!(UseKind);

impl UseKind {
    /// A shot's, bombardment or not as `bombard` says.
    pub(crate) fn shot(bombard: bool) -> UseKind {
        match bombard {
            true => UseKind::Bombardment,
            false => UseKind::Attack,
        }
    }
}

/// What a tick's shots do as they're fired: the hits landing at once,
/// the projectiles set flying, and what's summoned.
#[derive(Default)]
pub(crate) struct Fired {
    pub(crate) hits: Vec<Hit>,
    pub(crate) launched: Vec<Projectile>,
    pub(crate) casts: Vec<Cast>,
}

/// Damage a shot does to what it lands on, for the side that fired it.
pub(crate) struct Hit {
    target: Target,
    amount: f32,
    /// What fired it, unless it's a special operation's.
    from: Option<Target>,
    by: u32,
    /// How its use was started.
    used: UseKind,
    /// Its weapon's seconds between shots, which a bombardment's hit holds
    /// what it lands on by.
    recharge: f32,
    /// The morale it takes from the organization of the unit it lands on.
    morale: f32,
    /// Its damage's kind.
    kind: Option<Id>,
    /// Its damage is additive, on top of an attack's main damage.
    additive: bool,
    /// It's what the weapon's user did to itself.
    on_user: bool,
    /// A property it gives what it lands on, for so many seconds.
    gives: Option<(Id, f32)>,
    /// The health and the morale it gives back to what it lands on.
    helps: [f32; 2],
    /// The side what it lands on was on as the hit was made, if a shot
    /// made it.
    was: Option<u32>,
}

/// Who a strike is made for: what made it, if it's still there, and the
/// player it's for, and its main damage if that was fixed before.
#[derive(Debug, Clone, Copy)]
struct Striker {
    from: Option<Target>,
    by: u32,
    base: Option<f32>,
}

/// Whether a weapon fired `ago` seconds since, at `rate`, has recharged
/// over its `recharge`, allowing for rounding in the seconds.
pub(crate) fn recharged(ago: f32, rate: f32, recharge: f32) -> bool {
    ago * rate >= recharge - 1e-4
}

impl Hit {
    /// Whether it leaves `building` be: a shot made at another side's that
    /// its own side has taken over since, earlier in the tick. One that
    /// was its own as the shot was made, caught in its area, is hit.
    fn spares(&self, building: &crate::Building) -> bool {
        building.owner == self.by && self.was.is_some_and(|was| was != building.owner)
    }

    /// For a bombardment's hit, its weapon's seconds between shots.
    fn bombard(&self) -> Option<f32> {
        (self.used == UseKind::Bombardment).then_some(self.recharge)
    }

    #[cfg(test)]
    pub(crate) fn target(&self) -> Target {
        self.target
    }

    #[cfg(test)]
    pub(crate) fn amount(&self) -> f32 {
        self.amount
    }

    /// A hit of `by`'s special operation: a bombardment's, but the side's
    /// as a whole, so by nothing that could be kept out of supply or fired
    /// back at.
    pub(crate) fn strike(target: Target, amount: f32, by: u32, kind: Option<Id>) -> Hit {
        Hit {
            target,
            amount,
            from: None,
            by,
            used: UseKind::Bombardment,
            recharge: 0.0,
            morale: 0.0,
            kind,
            additive: false,
            on_user: false,
            gives: None,
            helps: [0.0; 2],
            was: None,
        }
    }

    /// It, with its damage `additive` or not.
    pub(crate) fn additive(self, additive: bool) -> Hit {
        Hit { additive, ..self }
    }
}

/// The fraction of an area shot's damage that reaches `d` from where it
/// lands: full within [`Weapon::full_within`], falling
/// evenly to [`Weapon::edge_damage`] at the edge.
fn falloff(weapon: &Weapon, d: f32) -> f32 {
    attenuated([weapon.full_within, weapon.area], weapon.edge_damage, d)
}

/// The fraction of damage that reaches `d` from the middle of an area
/// `[full, area]`: full within `full`, falling evenly to `edge` at `area`.
pub(crate) fn attenuated([full, area]: [f32; 2], edge: f32, d: f32) -> f32 {
    let full = full.min(area);
    // An edge factor above 1 would have damage grow outwards.
    if d <= full || area <= full || edge >= 1.0 {
        return 1.0;
    }
    let along = (d - full) / (area - full);
    1.0 + (edge - 1.0) * along
}

/// What damage of `kind` to `target` is multiplied by for its resistance,
/// with what the terrain properties it holds, `ground`, add: never so
/// little that resistance turns it aside altogether.
pub(crate) fn resistance(target: &Fighter, ground: &[&TerrainEffect], kind: &Id) -> f32 {
    let grounds = ground.iter().flat_map(|e| &e.resists);
    let resists = target.resists.get(kind).copied().unwrap_or(0.0)
        + (grounds.filter(|(k, _)| k == kind))
            .map(|(_, amount)| amount)
            .sum::<f32>();
    (1.0 - resists).max(MULTIPLY_FLOOR)
}

/// What a hit's main damage gets beyond its weapon's own: from what fired
/// it and from what it lands on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Blow {
    /// The attack efficiency it's dealt with.
    pub efficiency: f32,
    /// `AV_MELEE` or `AV_RANGED`, added to its main damage first.
    pub reach: f32,
    /// `AV`, added to its main damage after `reach`.
    pub attack: f32,
    /// Added to its target's defense.
    pub defense: f32,
    /// It ignores defense.
    pub vorpal: bool,
    /// Its main damage with `reach` and `attack` added already, fixed
    /// before it lands, as a projectile's is as it's fired.
    pub base: Option<f32>,
    /// `ModifierAttributeClampAdd`, which what's added holds up to.
    pub clamp: f32,
}

impl Default for Blow {
    fn default() -> Self {
        Blow {
            efficiency: 1.0,
            reach: 0.0,
            attack: 0.0,
            defense: 0.0,
            vorpal: false,
            base: None,
            clamp: 1.0,
        }
    }
}

/// What `by` adds to the main damage of a weapon `w`: by whether it fires
/// from afar, then for every attack.
fn attack_bonus(by: &CombatEffect, w: &Weapon) -> [f32; 2] {
    let reach = if w.projectile.is_some() {
        by.ranged
    } else {
        by.melee
    };
    [reach, by.attack]
}

/// `base` with `add` added, where what lowers it takes it no lower than
/// `clamp`, or `base` if that's less.
pub(crate) fn clamp_add(base: f32, add: f32, clamp: f32) -> f32 {
    (base + add).max(base.min(clamp))
}

/// A target's `defense` with the `DV` its properties `add`, never below 0.
pub(crate) fn defended(defense: f32, add: f32, clamp: f32) -> f32 {
    clamp_add(defense, add, clamp).max(0.0)
}

/// Health main damage `d` takes from `target`, scaled by `scale` and
/// `blow`'s efficiency: defence comes off first, then resistance takes its
/// share, and every hit does at least 1. `ground` is what the terrain
/// properties the target holds add to both, and `blow` what else adds to
/// the damage and to defense.
pub(crate) fn damage(
    d: &Damage,
    target: &Fighter,
    ground: &[&TerrainEffect],
    scale: f32,
    blow: Blow,
) -> f32 {
    let add = blow.defense + ground.iter().map(|e| e.defense).sum::<f32>();
    let defense = if blow.vorpal {
        0.0
    } else {
        defended(target.defense, add, blow.clamp)
    };
    let resist = resistance(target, ground, &d.kind);
    let amount =
        (blow.base).unwrap_or_else(|| raised(d.amount, [blow.reach, blow.attack], blow.clamp));
    ((blow.efficiency * amount * scale - defense) * resist).max(1.0)
}

/// Main damage of `amount` with `AV_MELEE` or `AV_RANGED`, `reach`, and
/// then `AV`, `attack`, added: only `AV` is held up, to `clamp`, never
/// below 0.
pub(crate) fn raised(amount: f32, [reach, attack]: [f32; 2], clamp: f32) -> f32 {
    clamp_add(amount + reach, attack, clamp).max(0.0)
}

/// Health additive damage `d` takes from `target` standing on `ground`:
/// only resistance lessens it.
pub(crate) fn added(d: &Damage, target: &Fighter, ground: &[&TerrainEffect]) -> f32 {
    d.amount * resistance(target, ground, &d.kind)
}

/// What `effect` does to `f`, standing on `ground`, with `scale` of falloff
/// and `blow` for main damage: the health it takes, the morale it takes
/// from its organization, and its damage's kind. Only main damage and
/// morale lessen away from an area's middle.
fn effect_does(
    effect: &WeaponHit,
    f: &Fighter,
    ground: &[&TerrainEffect],
    scale: f32,
    blow: Blow,
) -> (f32, f32, Option<Id>) {
    match &effect.does {
        Does::Main(d) => (damage(d, f, ground, scale, blow), 0.0, Some(d.kind.clone())),
        Does::Add(d) => (added(d, f, ground), 0.0, Some(d.kind.clone())),
        Does::Morale(amount) => (0.0, amount * scale, None),
        Does::Give { .. } | Does::Heal(_) | Does::Hearten(_) => (0.0, 0.0, None),
    }
}

/// The health and the morale `effect` gives back to what it reaches at
/// `scale` of its strength, `healing` added to the health
/// ([combat#heal-amount]).
///
/// [combat#heal-amount]: ../../../docs/spec/combat.toml
fn helps(effect: &WeaponHit, scale: f32, healing: f32) -> [f32; 2] {
    match effect.does {
        Does::Heal(health) => [(health + healing) * scale, 0.0],
        Does::Hearten(morale) => [0.0, morale * scale],
        _ => [0.0; 2],
    }
}

/// The property `effect` gives what it reaches, and for how many seconds.
fn given(effect: &WeaponHit) -> Option<(Id, f32)> {
    match &effect.does {
        Does::Give { property, seconds } => Some((property.clone(), *seconds)),
        _ => None,
    }
}

/// Of `things`, each with where its middle is and the radius of the
/// circle round it, those within `area` of `at` measured to that circle
/// that `fit`, with that distance; only the `max_targets` nearest by their
/// middles when that's above 0.
pub(crate) fn caught<T: Copy>(
    at: [f32; 2],
    area: f32,
    max_targets: u32,
    things: impl Iterator<Item = (T, [f32; 2], f32)>,
    fit: impl Fn(T) -> bool,
) -> Vec<(T, f32)> {
    let mut near: Vec<(f32, T, f32)> = things
        .filter_map(|(t, middle, radius)| {
            let middle = distance(at, middle);
            let edge = (middle - radius).max(0.0);
            (edge <= area && fit(t)).then_some((middle, t, edge))
        })
        .collect();
    if max_targets > 0 {
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        near.truncate(max_targets as usize);
    }
    near.into_iter().map(|(_, t, edge)| (t, edge)).collect()
}

/// What a shot is aimed at. A unit's last, as its effects see it, is what
/// its use was on, even where that's died by the time the shot goes off.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ShotAt {
    Thing(Target),
    /// A spot on the ground.
    Ground([f32; 2]),
}

impl ShotAt {
    pub(crate) fn thing(self) -> Option<Target> {
        match self {
            ShotAt::Thing(t) => Some(t),
            ShotAt::Ground(_) => None,
        }
    }
}

impl World {
    /// Each of `targets` with where it is and the circle round its soft
    /// shape, however it's turned, for [`caught`].
    pub(crate) fn soft_circles(
        &self,
        targets: impl Iterator<Item = Target>,
    ) -> impl Iterator<Item = (Target, [f32; 2], f32)> {
        targets.map(|t| {
            let f = self.fighter(t).expect("targets can fight");
            (t, self.position(t), bounding_radius(f.soft))
        })
    }

    /// [`World::soft_circles`] of what an area can catch: only things
    /// whose flags have them `targetable`.
    pub(crate) fn targetable_circles(&self) -> impl Iterator<Item = (Target, [f32; 2], f32)> {
        let targetable = |&t: &Target| self.fighter(t).is_some_and(|f| f.targetable);
        self.soft_circles(self.targets().filter(targetable))
    }

    /// What the properties `t` holds add to its fighting.
    pub(crate) fn effect(&self, t: Target) -> CombatEffect {
        match t {
            Target::Unit(u) => self.boost(u),
            Target::Building(b) => self.building_boost(b),
        }
    }

    /// What the properties the building at `b` holds add to its fighting:
    /// its template's own, its side's technologies on its kind, those it
    /// holds for a time and, unpacked from a regiment, the regiment's level.
    pub(crate) fn building_boost(&self, b: usize) -> CombatEffect {
        let building = &self.buildings[b];
        let on = self.weighed(Target::Building(b));
        let level = building.unpacked_from.and_then(|r| self.level_property(r));
        self.held_effect(
            building.owner,
            &building.template,
            &building.properties,
            &on,
            level,
        )
    }

    /// What a hit `from`'s `weapon` fires, or a special operation's
    /// without either, gets beyond the weapon's own landing on `to`.
    pub(crate) fn blow(&self, from: Option<Target>, weapon: Option<&Weapon>, to: Target) -> Blow {
        let by = from.map(|f| self.effect(f)).unwrap_or_default();
        let [reach, attack] = match weapon {
            Some(w) if from.is_some() => attack_bonus(&by, w),
            _ => [0.0; 2],
        };
        let spell = weapon.is_some_and(|w| w.spell);
        Blow {
            efficiency: if spell { 1.0 } else { self.efficiency(from) },
            reach,
            attack,
            defense: self.effect(to).defense,
            vorpal: weapon.is_some_and(|w| w.vorpal),
            base: None,
            clamp: self.rules.combat_value_rules.clamp_add,
        }
    }

    /// `t`'s weapons, in the order its template gives them.
    pub fn weapons(&self, t: Target) -> &[Weapon] {
        self.any_fighter(t).map_or(&[], |f| &f.weapons)
    }

    /// The unit at `u`'s weapons that it and its regiment decide about:
    /// all but its defender's, which fire only on their own.
    pub(crate) fn wielded(&self, u: usize) -> impl Iterator<Item = &Weapon> {
        (self.weapons(Target::Unit(u)).iter()).filter(|w| !w.defends)
    }

    /// The main damage of `t`'s weapon `i` as it stands now, with what
    /// `t`'s properties add to each hit, and the weapon's own.
    pub fn attack(&self, t: Target, i: usize) -> Option<(f32, f32)> {
        let weapon = self.weapons(t).get(i)?;
        let plain = weapon.main_damage().map(|d| d.amount).sum();
        Some((self.main_damage(t, weapon), plain))
    }

    /// The main damage of `weapon` fired by `t` now, with what `t`'s
    /// properties add to it, before attack efficiency.
    fn main_damage(&self, t: Target, weapon: &Weapon) -> f32 {
        let bonus = attack_bonus(&self.effect(t), weapon);
        (weapon.main_damage())
            .map(|d| raised(d.amount, bonus, self.rules.combat_value_rules.clamp_add))
            .sum()
    }

    /// What `t`'s properties multiply its weapons' rate of fire by.
    pub(crate) fn fire_rate(&self, t: Target) -> f32 {
        (1.0 + self.effect(t).recharge).max(MULTIPLY_FLOOR)
    }

    /// Whatever can be fired on: alive units and standing buildings.
    pub(crate) fn targets(&self) -> impl Iterator<Item = Target> + '_ {
        let units = (0..self.units.len()).map(Target::Unit);
        let buildings = (0..self.buildings.len()).map(Target::Building);
        units
            .chain(buildings)
            .filter(|&t| self.fighter(t).is_some())
    }

    /// What a target can take and deal, whether or not it's still there.
    pub fn any_fighter(&self, t: Target) -> Option<&Fighter> {
        match t {
            Target::Unit(u) => self.units[u].fighter.as_ref(),
            Target::Building(b) => Some(&self.buildings[b].fighter),
        }
    }

    /// What a target can take and deal, if it's still there to fire on.
    pub(crate) fn fighter(&self, t: Target) -> Option<&Fighter> {
        match t {
            Target::Unit(u) => self.units[u]
                .fighter
                .as_ref()
                .filter(|_| self.units[u].alive()),
            Target::Building(b) => {
                let b = &self.buildings[b];
                b.standing().then_some(&b.fighter)
            }
        }
    }

    /// A target's defence as damage finds it now, and its template's own,
    /// for one with a body.
    pub fn defense(&self, t: Target) -> Option<(f32, f32)> {
        let plain = self.any_fighter(t)?.defense;
        let ground = self
            .terrain_effects(t)
            .iter()
            .map(|e| e.defense)
            .sum::<f32>();
        let level = self.effect(t).defense;
        let clamp = self.rules.combat_value_rules.clamp_add;
        Some((defended(plain, ground + level, clamp), plain))
    }

    /// The player a target belongs to.
    pub fn owner(&self, t: Target) -> u32 {
        match t {
            Target::Unit(u) => self.organizations[self.units[u].organization].owner,
            Target::Building(b) => self.buildings[b].owner,
        }
    }

    /// Where a target is.
    pub fn position(&self, t: Target) -> [f32; 2] {
        match t {
            Target::Unit(u) => self.units[u].position,
            Target::Building(b) => self.buildings[b].position,
        }
    }

    /// How fast and which way a target moved over the last tick.
    pub(crate) fn velocity(&self, t: Target) -> [f32; 2] {
        match t {
            Target::Unit(u) => {
                let u = &self.units[u];
                [0, 1].map(|i| (u.position[i] - u.previous[i]) / self.step())
            }
            Target::Building(_) => [0.0; 2],
        }
    }

    /// How fast a target is going at the moment.
    fn moving_at(&self, t: Target) -> f32 {
        match t {
            Target::Unit(u) => self.units[u].speed,
            Target::Building(_) => 0.0,
        }
    }

    /// How far a point is from a target: to a building's edge, a unit's
    /// middle.
    pub(crate) fn reach(&self, from: [f32; 2], t: Target) -> f32 {
        match t {
            Target::Unit(u) => distance(from, self.units[u].position),
            Target::Building(b) => self.buildings[b].distance(from),
        }
    }

    /// Has each unit act on the ability it chooses and each building fire
    /// every weapon that's ready at what it can hit, then takes the dead
    /// out of the fight, so that all hit each other at once. Returns, for
    /// each unit hit, its organization and what fired.
    pub(crate) fn fight(&mut self) -> Vec<(usize, Target)> {
        let mut fired = Fired::default();
        self.air_shots(&mut fired);
        // What one asleep was told to use recharges meanwhile.
        let step = self.step();
        for building in &mut self.buildings {
            if building.fighter.notice.is_some() && !building.awake {
                building.fired_ago.iter_mut().for_each(|ago| *ago += step);
            }
        }
        // Buildings that defend themselves sit idle until woken, and once
        // woken fire even while disabled.
        let defends = |b: usize| self.buildings[b].fighter.notice.is_some();
        let disabled = (0..self.buildings.len())
            .filter(|&b| defends(b) && self.buildings[b].state == State::Disabled)
            .map(Target::Building);
        let shooters: Vec<Target> = (self.targets().chain(disabled))
            .filter(|&t| match t {
                // A site has no weapons until it's finished.
                Target::Building(b) if self.buildings[b].constructing => false,
                Target::Building(b) => !defends(b) || self.buildings[b].awake,
                Target::Unit(_) => true,
            })
            .collect();
        for s in shooters {
            match s {
                Target::Unit(u) => self.act(u, &mut fired),
                Target::Building(b) => self.building_volley(b, &mut fired),
            }
        }
        self.told_uses(&mut fired);
        // What's just fired keeps the aim it was launched with till next.
        self.follow_targets();
        let Fired {
            mut hits,
            launched,
            casts,
        } = fired;
        self.flying.extend(launched);
        self.land_projectiles(&mut hits);
        self.land_strikes(&mut hits);
        let mut fired_on = Vec::new();
        self.land_all(hits, &mut fired_on);
        for cast in casts {
            self.conjure(cast);
        }
        for u in 0..self.units.len() {
            if (self.units[u].target).is_some_and(|t| !self.still_there(u, t)) {
                self.units[u].target = None;
            }
        }
        for b in 0..self.buildings.len() {
            if (self.buildings[b].target).is_some_and(|t| self.fighter(t).is_none()) {
                self.buildings[b].target = None;
            }
        }
        fired_on
    }

    /// Has the unit at `u`, unless it's routing or not yet due to decide,
    /// choose what to take on and with which weapon, and act on it: turn
    /// to use the weapon, hold until it's ready or for [`WAIT_SECONDS`] if
    /// that's sooner, or go after its target. Its turrets turn back home
    /// once idle long enough.
    fn act(&mut self, u: usize, fired: &mut Fired) {
        // What flies fires as its sortie has it, in [`World::air_shots`].
        if self.units[u].aloft {
            return;
        }
        let step = self.step();
        let unit = &mut self.units[u];
        for ago in unit.fired_ago.iter_mut().chain(&mut unit.mended_ago) {
            *ago += step;
        }
        for aim in &mut unit.turrets {
            aim.idle += step;
        }
        self.act_now(u, fired);
        self.unit_volley(u, fired);
        let unit = &mut self.units[u];
        let turrets = unit.fighter.as_ref().map_or(&[][..], |f| &f.turrets[..]);
        for (aim, turret) in unit.turrets.iter_mut().zip(turrets) {
            if turret.reset.is_some_and(|r| aim.idle > r) {
                aim.turn(turret, turret.start, step);
            }
        }
    }

    /// The part of [`World::act`] that decides and fires.
    fn act_now(&mut self, u: usize, fired: &mut Fired) {
        let r = self.units[u].organization;
        if self.carry_on_attack(u, fired)
            || self.carry_on_mending(u)
            || self.held_back(u, r)
            || self.carry_on_use(u, fired)
        {
            return;
        }
        // Still on a target it's fighting, or a friend it's helping in the
        // fight, a new one doesn't hold it up.
        let was_fighting = (self.units[u].target).is_some_and(|t| {
            self.fighter(t).is_some()
                && (self.engaged_with(r, t) || !self.hostile(r, self.piece(t)))
        });
        if !self.lone(r) {
            self.list_candidates(r);
        }
        let mut rng = self.rng;
        let decided = self.decide_attack(u, &mut rng);
        self.rng = rng;
        let unit = &mut self.units[u];
        unit.decided = self.time;
        (unit.met, unit.afresh) = (None, false);
        match decided {
            Some((t, pick)) => self.take_on(u, r, t, pick, was_fighting, fired),
            None => self.find_nothing(u, r, fired),
        }
    }

    /// Whether the unit at `u`, of the organization at `r`, decides
    /// nothing this tick: routing, busy, coming down or told to use an
    /// ability.
    fn held_back(&mut self, u: usize, r: usize) -> bool {
        if self.organizations[r].routing() {
            // What hit it or it ran into while routing is behind it.
            let unit = &mut self.units[u];
            (unit.decided, unit.met) = (self.time, None);
            unit.cut_attack();
            return true;
        }
        if self.time < self.units[u].busy {
            return true;
        }
        // Coming down, it neither takes a target nor fires.
        if self.units[u].descent.is_some() {
            let unit = &mut self.units[u];
            (unit.target, unit.closing) = (None, None);
            unit.cut_attack();
            return true;
        }
        // One told to use an ability decides nothing else till it has.
        if self.told.iter().any(|x| x.by == Target::Unit(u)) {
            self.units[u].cut_attack();
            return true;
        }
        false
    }

    /// Has the attack the unit at `u` has started, if its shot's yet to go
    /// off, play on to its key point, and the shot go off there. Only its
    /// setting off cuts that short: one told to attack as it routs or
    /// comes down does too. Returns whether it's still attacking.
    fn carry_on_attack(&mut self, u: usize, fired: &mut Fired) -> bool {
        let using = self.units[u].using;
        let Some((using, due)) = using.and_then(|x| Some((x, x.due?))) else {
            return false;
        };
        if self.time < due {
            return true;
        }
        self.units[u].using = None;
        self.go_off(u, using, fired);
        self.time < self.units[u].busy
    }

    /// Goes on with the use the unit at `u` has started, if any, whatever
    /// becomes of the target: the turret follows one still there, and
    /// stops for one that's not. Returns whether it had one.
    fn carry_on_use(&mut self, u: usize, fired: &mut Fired) -> bool {
        let Some(using) = self.units[u].using else {
            return false;
        };
        let follows = match using.on {
            ShotAt::Thing(t) => self.fighter(t).is_some().then(|| self.position(t)),
            ShotAt::Ground(at) => Some(at),
        };
        if follows.is_some_and(|at| !self.turn_to_use(u, using.weapon, at)) {
            return true;
        }
        self.start_attack(u, using, fired);
        true
    }

    /// What the unit at `u`, of the organization at `r`, does with nothing
    /// to attack.
    fn find_nothing(&mut self, u: usize, r: usize, fired: &mut Fired) {
        // Ordered alone after a thing it no longer has a weapon for, its
        // order's over.
        if let Some(Errand::Attack(_)) = self.units[u].errand {
            self.end_errand(u);
            return;
        }
        if self.lone(r) && matches!(self.organizations[r].order, Order::Pursue(_)) {
            self.call_off_lone_attack(u);
            return;
        }
        self.units[u].target = None;
        if self.units[u].shelling.is_some() {
            self.bombard_with(u, fired);
            return;
        }
        self.mend(u);
    }

    /// Has the unit at `u`, of the organization at `r`, take on `t` as
    /// `pick` says: closing on it, waiting, or starting a use on it.
    fn take_on(
        &mut self,
        u: usize,
        r: usize,
        t: Target,
        pick: crate::abilities::Pick,
        was_fighting: bool,
        fired: &mut Fired,
    ) {
        let unit = &mut self.units[u];
        let taken_up = unit.target.replace(t) != Some(t);
        unit.working_on = None;
        // What it's taken on instead is attacked under the same order.
        if let Some(Errand::Attack(_)) = unit.errand {
            unit.errand = Some(Errand::Attack(t));
        }
        if taken_up && self.lone(r) && !self.ordered_to_attack(r, t) {
            // Standing alone, it forgets what it was doing for the fight,
            // an earlier target included, so stands once it's over.
            self.organizations[r].take_order(Order::Move);
            self.units[u].shelling = None;
        }
        if taken_up && !was_fighting && !self.lone(r) && self.react(u) {
            return;
        }
        let unit = &mut self.units[u];
        if pick.rating == Rating::MoveIntoRange {
            unit.closing = Some(pick.range);
            return;
        }
        if unit.closing.take().is_some() {
            unit.halt();
        }
        if pick.rating == Rating::Wait {
            let most = WAIT_SECONDS;
            self.units[u].busy = self.time + self.recharged_in(u, pick.weapon, most);
            self.units[u].afresh = self.afresh_after_wait(u, pick.weapon, t);
            return;
        }
        let using = self.use_of(u, pick.weapon, ShotAt::Thing(t));
        self.units[u].afresh = self.afresh_after_use(u, pick.weapon, t);
        self.start_use(u, using, fired);
    }

    /// A use of its weapon `w` the unit at `u` starts now on `on`.
    pub(crate) fn use_of(&self, u: usize, w: usize, on: ShotAt) -> Use {
        let s = Target::Unit(u);
        Use {
            weapon: w,
            on,
            at: self.aimed_point(on),
            bombard: self.bombards(s, &self.weapons(s)[w]),
            due: None,
        }
    }

    /// Has the unit at `u` start `using`: turn toward its target, and
    /// attack at once if it's already pointing there.
    fn start_use(&mut self, u: usize, using: Use, fired: &mut Fired) {
        match self.turn_to_use(u, using.weapon, using.at) {
            true => self.start_attack(u, using, fired),
            false => self.units[u].using = Some(using),
        }
    }

    /// Has the unit at `u`, turned to its target, start the attack of
    /// `using`, whose shot goes off at the key point of its animation in
    /// the stance it holds, or at once without one
    /// ([combat#shot-at-key-point]).
    ///
    /// [combat#shot-at-key-point]: ../../../docs/spec/combat.toml
    pub(crate) fn start_attack(&mut self, u: usize, using: Use, fired: &mut Fired) {
        let key = self.play_attack(u, using.weapon, using.on);
        if key > 0.0 {
            let due = Some(self.time + key);
            self.units[u].using = Some(Use { due, ..using });
            return;
        }
        self.units[u].using = None;
        self.go_off(u, using, fired);
    }

    /// Has the unit at `u` go through the motions of an attack with its
    /// weapon `w` on `on`, busy till the use is over. Returns the seconds
    /// till its shot goes off.
    fn play_attack(&mut self, u: usize, w: usize, on: ShotAt) -> f32 {
        let weapon = &self.weapons(Target::Unit(u))[w];
        let (lasts, animation) = (weapon.choice.lasts, weapon.animation.clone());
        let [key, length] = self.play_use(u, animation.as_deref(), lasts);
        self.units[u].attack = Some(Attack {
            started: self.time,
            ends: self.time + length,
            weapon: w,
            on,
        });
        key
    }

    /// Has the unit at `u` start a use that plays the animation `ids`,
    /// busy and standing for the seconds it `lasts`. Returns the seconds
    /// to that animation's key point in the stance it holds, and to its
    /// end: none without one.
    pub(crate) fn play_use(&mut self, u: usize, ids: Option<&str>, lasts: f32) -> [f32; 2] {
        self.play_once(u, ids);
        let till = self.time + lasts;
        let unit = &mut self.units[u];
        (unit.busy, unit.used_till) = (till, till);
        let unit = &self.units[u];
        let set = self.animations_in(u, unit.stance.as_ref());
        (ids.zip(set))
            .and_then(|(ids, set)| {
                let ids = Id::from(ids);
                Some([*set.keys.get(&ids)?, *set.lengths.get(&ids)?])
            })
            .unwrap_or_default()
    }

    /// Has the shot of the unit at `u`'s `using` go off, if
    /// [`World::shot_at`] finds it can and it can be paid for. One that
    /// can't leaves the ability charged, but the use plays out all the
    /// same.
    fn go_off(&mut self, u: usize, using: Use, fired: &mut Fired) {
        let (s, w) = (Target::Unit(u), using.weapon);
        let weapon = &self.weapons(s)[w];
        let Some(aimed) = self.shot_at(s, weapon, using.on, using.at) else {
            return;
        };
        let cost = weapon.mana_cost;
        match self.sortie_of(s) {
            Some(x) if self.sorties[x].mana < cost => return,
            Some(x) => self.sorties[x].mana -= cost,
            None => {}
        }
        self.discharge(u, using, aimed, fired);
    }

    /// Where `s`'s shot with `weapon` on `on` goes off, tested afresh as it
    /// does but for its distance: at a thing while it's still there to fire
    /// on; at the ground under its body once it's died, or at `from`, where
    /// it stood as the use started, once it's left the map, for a weapon
    /// that can be fired at the ground. `None` for a shot that can't go off
    /// ([combat#target-gone-while-turning]).
    ///
    /// [combat#target-gone-while-turning]: ../../../docs/spec/combat.toml
    pub(crate) fn shot_at(
        &self,
        s: Target,
        weapon: &Weapon,
        on: ShotAt,
        from: [f32; 2],
    ) -> Option<ShotAt> {
        if let ShotAt::Thing(t) = on
            && self.fighter(t).is_some()
        {
            let hits = self.can_target(s, weapon, t)
                && self.in_arc(s, weapon, t)
                && !self.nothing_to_give(weapon, t);
            return hits.then_some(on);
        }
        let at = match on {
            ShotAt::Ground(at) => at,
            ShotAt::Thing(Target::Unit(v)) if self.units[v].left.is_some() => from,
            // A building never moves, so where it stood is where it lies.
            ShotAt::Thing(t) => self.position(t),
        };
        let fires = weapon.aims_at_ground() && self.in_arc_at(s, weapon, at);
        fires.then_some(ShotAt::Ground(at))
    }

    /// Whether `s` could aim `weapon` at the ground at `at`, `gap` away,
    /// leaving its range aside.
    pub(crate) fn could_aim_at_spot(
        &self,
        s: Target,
        weapon: &Weapon,
        at: [f32; 2],
        gap: Option<f32>,
    ) -> bool {
        weapon.aims_at_ground()
            && !gap.is_some_and(|g| weapon.too_near(g))
            && self.in_arc_at(s, weapon, at)
    }

    /// The turret the unit at `u`'s weapon `w` is on, by index into its
    /// fighter's, if it's on one that can turn: one that can't counts as
    /// none.
    pub(crate) fn turret_for(&self, u: usize, w: usize) -> Option<usize> {
        let fighter = self.units[u].fighter.as_ref()?;
        let i = fighter.weapons.get(w)?.aimed_by?;
        let turret = fighter.turrets.get(i)?;
        (turret.turn_rate > 0.0 && turret.sweep > 0.0).then_some(i)
    }

    /// Turns the unit at `u` toward `at` for its weapon `w`: the weapon's
    /// turret by a step's worth, or else the unit itself at once, whether
    /// or not it can move. Returns whether it's ready to fire there.
    pub(crate) fn turn_to_use(&mut self, u: usize, w: usize, at: [f32; 2]) -> bool {
        let step = self.step();
        let turret = self.turret_for(u, w);
        let unit = &mut self.units[u];
        let Some(fighter) = &unit.fighter else {
            return false;
        };
        let Some(i) = turret else {
            if let Some(to) = crate::heading(unit.position, at) {
                unit.facing = to;
            }
            return true;
        };
        let turret = fighter.turrets[i].clone();
        let yaw = crate::yaw_to(unit.position, unit.facing, &turret, at);
        fill_turrets(&mut unit.turrets, &fighter.turrets);
        let aim = &mut unit.turrets[i];
        aim.idle = 0.0;
        yaw.is_none_or(|yaw| aim.turn(&turret, yaw, step))
    }

    /// Has the plane at `u` fire its weapon `w` at `aimed` as it flies,
    /// with no key point to wait for.
    pub(crate) fn fire(&mut self, u: usize, w: usize, aimed: ShotAt, fired: &mut Fired) {
        let using = self.use_of(u, w, aimed);
        self.play_attack(u, w, aimed);
        self.discharge(u, using, aimed, fired);
    }

    /// Has the unit at `u` make the shot of `using`, at `aimed`, recharging
    /// from the start of its attack ([combat#recharge-time]).
    ///
    /// [combat#recharge-time]: ../../../docs/spec/combat.toml
    fn discharge(&mut self, u: usize, using: Use, aimed: ShotAt, fired: &mut Fired) {
        let w = using.weapon;
        let unit = &mut self.units[u];
        unit.shot = Some((self.time, w));
        unit.shot_at = Some(using.on);
        unit.fired_ago[w] = unit.attack.map_or(0.0, |a| self.time - a.started);
        unit.fired_in_fight = true;
        let s = Target::Unit(u);
        let weapon = &self.weapons(s)[w];
        self.units[u].applied = self.shoot(s, w, weapon, aimed, using.bombard, fired);
    }

    /// Moves where each projectile flying at a thing lands to where that
    /// thing is now, led by how far it goes in the flight time left, dead
    /// or alive. One whose target has left the map keeps where it last
    /// aimed.
    fn follow_targets(&mut self) {
        let mut flying = std::mem::take(&mut self.flying);
        for p in &mut flying {
            let Some(t) = p.target.filter(|&t| self.target_on_map(t)) else {
                continue;
            };
            // One that never lands, a bomb from what stands still, has no
            // flight time left to lead by.
            if centred_on_user(&p.shot) || p.lands == f32::INFINITY {
                continue;
            }
            let left = (p.lands - self.time).max(0.0);
            p.at = ahead(self.aim_on(t, p.set_off), self.velocity(t), left);
        }
        self.flying = flying;
    }

    /// Whether `t` is still on the map, its body or remains included.
    pub(crate) fn target_on_map(&self, t: Target) -> bool {
        match t {
            Target::Unit(u) => self.unit_on_map(u),
            Target::Building(b) => self.building_on_map(b),
        }
    }

    /// Where a projectile setting off from `from` aims on `t` where it is:
    /// the edge of its target shape facing `from`, or for one in the air,
    /// where it is.
    fn aim_on(&self, t: Target, from: [f32; 2]) -> [f32; 2] {
        let at = self.position(t);
        if matches!(t, Target::Unit(u) if self.units[u].in_air()) {
            return at;
        }
        let Some(way) = heading(at, from) else {
            return at;
        };
        let Some(f) = self.any_fighter(t) else {
            return at;
        };
        match f.target {
            Shape::Circle { radius } => ahead(at, way, radius),
            // Near, but not quite, where the line from `from` crosses the
            // outline: out by the soft radius, then pulled back onto it.
            Shape::Rect { .. } => self
                .outline(t)
                .nearest(ahead(at, way, bounding_radius(f.soft))),
            Shape::Point => at,
        }
    }

    /// Has each projectile due to land strike where it lands, whether or
    /// not its shooter is still there ([combat#projectile-shooter-gone]),
    /// and keeps a note of its landing.
    ///
    /// [combat#projectile-shooter-gone]: ../../../docs/spec/combat.toml
    fn land_projectiles(&mut self, hits: &mut Vec<Hit>) {
        let now = self.time;
        let (landed, flying): (Vec<_>, Vec<_>) = std::mem::take(&mut self.flying)
            .into_iter()
            .partition(|p| p.lands <= now);
        self.flying = flying;
        self.landings.retain(|l| l.time + LANDINGS_KEPT > now);
        for p in landed {
            // A shooter that's still there lends the hit its side and
            // efficiency as they are now; once it's gone the projectile's
            // own side has it, at full strength.
            let from = p.from.filter(|&s| self.fighter(s).is_some());
            let by = from.map_or(p.by, |s| self.owner(s));
            let user = User {
                player: by,
                thing: from,
            };
            // What's still there but no longer fit to be fired on, or that
            // would refuse it now, takes nothing, nor does anything round
            // it.
            let unfit = p.target.is_some_and(|t| {
                self.fighter(t).is_some_and(|f| {
                    !f.targetable
                        || !self.reaches(user, &p.shot.targets, t)
                        || self.nothing_to_give(&p.shot, t)
                })
            });
            let applied = match unfit {
                true => Vec::new(),
                false => self.strike_as(
                    &p.shot,
                    p.at,
                    p.target,
                    Striker {
                        from,
                        by,
                        base: Some(p.damage),
                    },
                    UseKind::shot(p.bombard),
                    hits,
                ),
            };
            let target = p.target.map_or(ShotAt::Ground(p.at), ShotAt::Thing);
            self.landings.push(Landing {
                time: now,
                lands: p.lands,
                from: p.from,
                by: p.by,
                weapon: p.weapon,
                shot: p.shot,
                target,
                at: p.at,
                applied,
            });
        }
    }

    /// Has building `b` fire every weapon that's ready at what it can hit,
    /// turning its turrets to their targets first.
    fn building_volley(&mut self, b: usize, fired: &mut Fired) {
        let building = &mut self.buildings[b];
        let mut v = Volley {
            // Nothing aiming reads turrets' yaw, so it's left out meanwhile.
            turrets: std::mem::take(&mut building.turrets),
            fired_ago: std::mem::take(&mut building.fired_ago),
            aimed: std::mem::take(&mut building.aimed),
            target: building.target,
            shot: building.shot,
            shot_at: building.shot_at,
            applied: None,
        };
        let step = self.step();
        for ago in &mut v.fired_ago {
            *ago += step;
        }
        for aim in &mut v.turrets {
            aim.idle += step;
        }
        self.volley(Target::Building(b), &mut v, fired);
        let b = &mut self.buildings[b];
        for (aim, turret) in v.turrets.iter_mut().zip(&b.fighter.turrets) {
            if turret.reset.is_some_and(|r| aim.idle > r) {
                aim.turn(turret, turret.start, step);
            }
        }
        (b.fired_ago, b.target, b.shot, b.turrets) = (v.fired_ago, v.target, v.shot, v.turrets);
        (b.aimed, b.shot_at) = (v.aimed, v.shot_at);
        if let Some(applied) = v.applied {
            b.applied = applied;
        }
    }

    /// Has the unit at `u`, if its defender weapons are awake, fire them as
    /// a building that defends itself does, whatever it and its regiment
    /// are doing: they neither stop it nor hold up its own abilities.
    fn unit_volley(&mut self, u: usize, fired: &mut Fired) {
        let unit = &mut self.units[u];
        let (Some(defender), Some(fighter)) = (&mut unit.defender, &unit.fighter) else {
            return;
        };
        if !defender.awake {
            return;
        }
        fill_turrets(&mut unit.turrets, &fighter.turrets);
        let mut v = Volley {
            turrets: std::mem::take(&mut unit.turrets),
            // Its weapons recharge as it acts.
            fired_ago: std::mem::take(&mut unit.fired_ago),
            aimed: std::mem::take(&mut defender.aimed),
            target: None,
            shot: defender.shot,
            shot_at: defender.shot_at,
            applied: None,
        };
        self.volley(Target::Unit(u), &mut v, fired);
        let unit = &mut self.units[u];
        (unit.turrets, unit.fired_ago) = (v.turrets, v.fired_ago);
        let Some(defender) = &mut unit.defender else {
            return;
        };
        (defender.aimed, defender.shot, defender.shot_at) = (v.aimed, v.shot, v.shot_at);
        if let Some(applied) = v.applied {
            defender.applied = applied;
        }
    }

    /// Has `s` fire each weapon it fires on its own that's ready at what it
    /// can hit, turning its turrets to their targets first, with what of
    /// `s` it reads and changes in `v`.
    fn volley(&self, s: Target, v: &mut Volley, fired: &mut Fired) {
        let Some(fighter) = self.any_fighter(s) else {
            return;
        };
        let (position, facing) = (self.position(s), self.facing(s));
        v.aimed.resize(fighter.weapons.len(), None);
        // Only a weapon that's fired since its shooter last stood still
        // needs the rate: one that hasn't is ready at any.
        let mut rate = None;
        for (w, weapon) in fighter.weapons.iter().enumerate() {
            // A weapon drops what's left its reach.
            if (v.aimed[w])
                .is_some_and(|t| self.fighter(t).is_none() || !self.can_hit(s, weapon, t))
            {
                v.aimed[w] = None;
            }
            if !defends_with(s, weapon) {
                continue;
            }
            // The rate is read as the time is checked, so a change to it
            // shortens or lengthens a recharge under way.
            let ready = v.fired_ago[w].is_infinite() || {
                let rate = *rate.get_or_insert_with(|| self.fire_rate(s));
                recharged(v.fired_ago[w], rate, weapon.recharge)
            };
            if !ready {
                continue;
            }
            v.aimed[w] = self.aim(s, weapon, v.aimed[w]);
            let Some(t) = v.aimed[w] else {
                continue;
            };
            v.target = Some(t);
            // A turret must point at its target first. A told use on the
            // same turret pulls it too, neither waiting for the other.
            if let Some(i) = weapon.aimed_by {
                let turret = &fighter.turrets[i];
                v.turrets[i].idle = 0.0;
                let pointing = match crate::yaw_to(position, facing, turret, self.position(t)) {
                    Some(yaw) => v.turrets[i].turn(turret, yaw, self.step()),
                    None => true,
                };
                if !pointing {
                    continue;
                }
            }
            v.shot = Some((self.time, w));
            v.fired_ago[w] = 0.0;
            let bombard = self.bombards(s, weapon);
            v.shot_at = Some(ShotAt::Thing(t));
            v.applied = Some(self.shoot(s, w, weapon, ShotAt::Thing(t), bombard, fired));
        }
    }

    /// Has building `b` fire its weapon `w` once at what it's aimed at.
    pub(crate) fn building_fire(
        &mut self,
        b: usize,
        w: usize,
        aimed: ShotAt,
        bombard: bool,
        fired: &mut Fired,
    ) {
        let building = &mut self.buildings[b];
        building.shot = Some((self.time, w));
        building.fired_ago[w] = 0.0;
        let weapon = &self.buildings[b].fighter.weapons[w];
        let applied = self.shoot(Target::Building(b), w, weapon, aimed, bombard, fired);
        self.buildings[b].applied = applied;
    }

    /// What a shot by `s` with its `weapon`, its `w`th, does as it's fired,
    /// and the things it's applied to then: none for a projectile, applied
    /// as it lands.
    fn shoot(
        &self,
        s: Target,
        w: usize,
        weapon: &Weapon,
        aimed: ShotAt,
        bombard: bool,
        fired: &mut Fired,
    ) -> Vec<Target> {
        let by = self.owner(s);
        self.use_on_user(weapon, (s, by), &mut fired.hits);
        fired.casts.extend(self.cast_of(s, weapon, aimed));
        if weapon.volley_area > 0.0 {
            return self.volley_of(s, w, weapon, aimed, bombard, fired);
        }
        match weapon.flight {
            Some(flight) => {
                let shot = self.launch((s, by), w, weapon, flight, aimed, bombard);
                fired.launched.push(shot);
                Vec::new()
            }
            None => {
                let at = self.impact(s, weapon, self.aimed_point(aimed));
                self.strike(
                    weapon,
                    at,
                    aimed.thing(),
                    (s, by),
                    UseKind::shot(bombard),
                    &mut fired.hits,
                )
            }
        }
    }

    /// What a volley by `s` with its `weapon`, its `w`th, aimed at
    /// `aimed`, does as it's fired: each valid target within its volley
    /// area of where it's aimed, up to its most, the nearest first, is
    /// struck as though the weapon were aimed at it alone, whatever its
    /// range. Gives the things it's applied to then: none for a
    /// projectile's, whose strikes land with them.
    fn volley_of(
        &self,
        s: Target,
        w: usize,
        weapon: &Weapon,
        aimed: ShotAt,
        bombard: bool,
        fired: &mut Fired,
    ) -> Vec<Target> {
        let by = self.owner(s);
        let user = self.user(s);
        let at = self.impact(s, weapon, self.aimed_point(aimed));
        let fits = |t| self.reaches(user, &weapon.targets, t);
        let picked = caught(
            at,
            weapon.volley_area,
            weapon.max_targets,
            self.targetable_circles(),
            fits,
        );
        let mut applied = Vec::new();
        for (t, _) in picked {
            if let Some(flight) = weapon.flight {
                // Each lands on its own target, as a single shot does.
                let shot = self.launch((s, by), w, weapon, flight, ShotAt::Thing(t), bombard);
                fired.launched.push(shot);
                continue;
            }
            // One that would refuse it takes its place and gets nothing.
            if self.nothing_to_give(weapon, t) {
                continue;
            }
            // Without a projectile, an area blast is centred where the
            // volley's aimed, once for each target.
            let strike_at = match weapon.area > 0.0 {
                true => at,
                false => self.position(t),
            };
            let hits = &mut fired.hits;
            let used = UseKind::shot(bombard);
            applied.extend(self.strike(weapon, strike_at, Some(t), (s, by), used, hits));
        }
        applied
    }

    /// Where the area of `s`'s `weapon` is centred for a shot landing at
    /// `at`: round `s` where it stands for one centred on its user.
    fn impact(&self, s: Target, weapon: &Weapon, at: [f32; 2]) -> [f32; 2] {
        match centred_on_user(weapon) {
            true => self.position(s),
            false => at,
        }
    }

    /// Where `aimed` is now.
    pub(crate) fn aimed_point(&self, aimed: ShotAt) -> [f32; 2] {
        match aimed {
            ShotAt::Thing(t) => self.position(t),
            ShotAt::Ground(at) => at,
        }
    }

    /// The projectile `s`, of player `by`, fires with its weapon `w` at
    /// `aimed`: flying for its life if it has one, else from `s` to where it
    /// aims at its speed, or a bomb at the speed of what drops it, and
    /// aimed ahead of a moving target by as far as it moves in that time.
    /// Heights aren't simulated, so distances are across the ground.
    fn launch(
        &self,
        (s, by): (Target, u32),
        w: usize,
        weapon: &Weapon,
        flight: data::Flight,
        aimed: ShotAt,
        bombard: bool,
    ) -> Projectile {
        let set_off = self.position(s);
        let aim = match aimed {
            ShotAt::Thing(t) => self.aim_on(t, set_off),
            ShotAt::Ground(at) => at,
        };
        let speed = match flight.kind {
            data::FlightKind::Bomb => self.moving_at(s),
            _ => flight.speed,
        };
        let seconds = match (flight.life > 0.0, speed > 0.0) {
            (true, _) => flight.life,
            (false, true) => distance(set_off, aim) / speed,
            // A bomb from what's standing still takes forever to fall.
            (false, false) if flight.kind == data::FlightKind::Bomb => f32::INFINITY,
            (false, false) => 0.0,
        };
        let velocity = aimed.thing().map_or([0.0; 2], |t| self.velocity(t));
        let led = match seconds.is_finite() {
            true => ahead(aim, velocity, seconds),
            false => aim,
        };
        Projectile {
            from: Some(s),
            by,
            weapon: Some(w),
            shot: weapon.clone(),
            damage: self.main_damage(s, weapon),
            target: aimed.thing(),
            set_off,
            at: self.impact(s, weapon, led),
            lands: self.time + seconds,
            fired: self.time,
            bombard,
            saved_as: None,
        }
    }

    /// Counts the unit at `u`, just killed by hits, as lost, noting it
    /// among those `killed`.
    fn bury(&mut self, u: usize, killed: &mut Vec<usize>) {
        self.mourn(u);
        self.lost_member(u);
        killed.push(u);
    }

    /// Takes a hit's damage off what it lands on. A building whose health
    /// runs out is captured by the hit's owner if it can be, else destroyed
    /// if it can be, else disabled.
    pub(crate) fn land_all(&mut self, hits: Vec<Hit>, fired_on: &mut Vec<(usize, Target)>) {
        // A unit one effect of a use kills still takes the use's later
        // effects, the last of them its last hit, before its death counts.
        let mut dying: Option<(usize, Option<Target>, u32)> = None;
        let mut killed = Vec::new();
        for hit in hits {
            let (from, by) = (hit.from, hit.by);
            let of_use = move |u| (u, from, by);
            let follows = matches!(hit.target, Target::Unit(u) if dying == Some(of_use(u)));
            if !follows && let Some((u, ..)) = dying.take() {
                self.bury(u, &mut killed);
            }
            if let Target::Unit(u) = hit.target {
                let r = self.units[u].organization;
                let alive = self.units[u].alive();
                // Only what carries damage, its kind, is bombardment: an
                // effect that only takes morale or gives a property isn't.
                let damages = hit.kind.is_some();
                match (hit.bombard(), hit.from) {
                    // Bombardment keeps what it hurts out of supply rather
                    // than drawing its fire. A member away from its
                    // organization counts as itself, so not against it.
                    (Some(recharge), Some(from)) if alive => {
                        if damages && self.judged_with(u) {
                            self.shell(Piece::Organization(r), from, recharge);
                        }
                    }
                    // Only an attack's hit draws its fire.
                    (None, Some(from)) if hit.used == UseKind::Attack => fired_on.push((r, from)),
                    _ => {}
                }
            }
            let target = hit.target;
            // Only on what the hit itself lands on: a living unit, or a
            // standing building its shot hasn't been spared.
            let takes = match target {
                Target::Unit(u) => self.units[u].alive(),
                Target::Building(b) => {
                    let building = &self.buildings[b];
                    building.standing() && !hit.spares(building)
                }
            };
            if let Target::Building(b) = target
                && takes
                && hit.kind.is_some()
                && let (Some(recharge), Some(from)) = (hit.bombard(), hit.from)
            {
                self.shell(Piece::Building(b), from, recharge);
            }
            if let Some((property, seconds)) = hit.gives.as_ref().filter(|_| takes) {
                let kind = self.rules.enchantment_types.get(property).cloned();
                self.bestow(target.into(), hit.by, property, *seconds, kind.as_ref());
            }
            let [health, morale] = hit.helps.map(|h| if takes { h } else { 0.0 });
            if health > 0.0 {
                self.heal(target, health, hit.from);
            }
            if let Target::Unit(u) = target {
                self.gain_morale(self.units[u].organization, morale);
            }
            if self.strike_down(hit, follows)
                && let Target::Unit(u) = target
            {
                dying = Some(of_use(u));
            }
        }
        if let Some((u, ..)) = dying {
            self.bury(u, &mut killed);
        }
        // An aircraft's goes off where it comes down. Anything else's goes
        // off as its death has played, here only for a death that plays
        // in no time; one under his parachute's again as he lands.
        for u in killed {
            let unit = &self.units[u];
            if !unit.aloft && unit.dying == 0.0 {
                self.set_off_death(Target::Unit(u));
            }
        }
    }

    /// Sets off the on-death ability of each unit whose death has just
    /// played, as its remains' time starts. A death shorter than a step plays
    /// out over the next, so one set off after this has looked still goes off. One that came down dead
    /// under his parachute before that had a start as he landed too, even
    /// on this very tick, and his remains start over from this one. An
    /// aircraft's goes off only as it hits the ground, whatever death the
    /// data gave it.
    pub(crate) fn set_off_played_deaths(&mut self) {
        let (now, step) = (self.time, self.step());
        for u in 0..self.units.len() {
            let unit = &self.units[u];
            let played = unit.died.is_some_and(|d| {
                unit.dying > 0.0 && (now..now + step).contains(&(d + unit.dying.max(step)))
            });
            if played && !unit.aloft && self.crashed(u).is_none() {
                self.set_off_death(Target::Unit(u));
            }
        }
    }

    /// Fires the on-death ability of `s`, a unit or building, if it has
    /// one, where it is.
    pub(crate) fn set_off_death(&mut self, s: Target) {
        let Some(weapon) = self.any_fighter(s).and_then(|f| f.on_death.clone()) else {
            return;
        };
        let (at, by) = (self.position(s), self.owner(s));
        let mut hits = Vec::new();
        self.strike(&weapon, at, Some(s), (s, by), UseKind::Reaction, &mut hits);
        self.land_all(hits, &mut Vec::new());
        if let Some(cast) = self.cast_of(s, &weapon, ShotAt::Thing(s)) {
            self.conjure(Cast {
                dying: true,
                ..cast
            });
        }
    }

    /// Lands a hit, a unit it kills counting as dead at once.
    pub(crate) fn land(&mut self, hit: Hit) {
        self.land_all(vec![hit], &mut Vec::new());
    }

    /// Takes a hit's damage off what it lands on, as [`World::land`] does,
    /// but leaves a unit it kills to be mourned by the caller: returns
    /// whether it killed one. One that `follows` a hit of the same use
    /// that killed its unit still counts as that unit's last hit.
    fn strike_down(&mut self, hit: Hit, follows: bool) -> bool {
        let now = self.time;
        let window = self.rules.siege_seconds;
        let filters = &self.rules.damage_filters;
        let struck = Struck {
            from: hit.from,
            by: hit.by,
            at: now,
            filter: (hit.kind.as_ref())
                .and_then(|k| filters.get(k).copied())
                .unwrap_or(data::ANY_DAMAGE),
            damage: hit.amount,
            used: hit.used,
        };
        match hit.target {
            Target::Unit(u) => {
                let owner = self.organizations[self.units[u].organization].owner;
                let enemy = self.sides.relation(hit.by, owner) == Relation::Enemy;
                let harmful = enemy && hit.amount > 0.0;
                let unit = &mut self.units[u];
                if !unit.alive() && !follows {
                    return false;
                }
                // One that follows the hit that killed its unit is taken
                // too, though there's no health left to take it from.
                let taken = hit.amount > 0.0;
                if harmful {
                    besiege(&mut unit.besieged, now + window);
                    unit.struck = Some(struck);
                }
                let dead = !follows && {
                    unit.health -= hit.amount;
                    unit.health <= 0.0
                };
                if dead {
                    unit.die(now);
                }
                if taken {
                    let kind = hit.kind.clone();
                    self.note_damage(hit.target, hit.amount, hit.from, kind, hit.additive);
                }
                let r = self.units[u].organization;
                if harmful {
                    self.organizations[r].struck = Some(struck);
                }
                if enemy || hit.on_user {
                    self.lose_morale(r, hit.morale, true);
                }
                dead
            }
            Target::Building(b) => {
                let building = &mut self.buildings[b];
                // What a side took over earlier in the tick isn't hurt by
                // its shots made at it before.
                let own = hit.spares(building);
                if !building.standing() || own {
                    return false;
                }
                if self.sides.relation(hit.by, building.owner) == Relation::Enemy
                    && hit.amount > 0.0
                {
                    building.struck = Some(struck);
                    besiege(&mut building.besieged, now + window);
                    self.attacked(b, hit.from, now + window);
                }
                let building = &mut self.buildings[b];
                building.health -= hit.amount;
                let fell = building.health <= 0.0;
                self.share_ring_health(b);
                if hit.amount > 0.0 {
                    let kind = hit.kind.clone();
                    self.note_damage(hit.target, hit.amount, hit.from, kind, hit.additive);
                }
                if fell {
                    // Only an attack's hit by another side takes a building;
                    // any other leaves it as a special operation's does.
                    let owner = self.buildings[b].owner;
                    let takes = hit.used == UseKind::Attack && hit.by != owner;
                    match hit.from.filter(|_| takes) {
                        Some(from) => {
                            self.fall(b, Some(hit.by));
                            if self.buildings[b].owner != owner {
                                self.credit_fall(b, from, true);
                            }
                        }
                        None => self.fall_unclaimed(b),
                    }
                }
                false
            }
        }
    }

    /// Takes from each building what its own properties cost it, a second
    /// at a time from when it was put on the map: plain loss, whatever its
    /// defence.
    pub(crate) fn decay(&mut self) {
        for b in 0..self.buildings.len() {
            let building = &self.buildings[b];
            let created = building.created;
            let rate = self.rules.decays.get(&building.template);
            let Some(&rate) = rate.filter(|_| building.standing()) else {
                continue;
            };
            if crate::falls_due(self.time, self.step(), created, crate::BEAT) {
                self.buildings[b].health -= rate;
                self.share_ring_health(b);
                if rate > 0.0 {
                    self.note_damage(Target::Building(b), rate, None, None, false);
                }
                if self.buildings[b].health <= 0.0 {
                    self.fall(b, None);
                }
            }
        }
    }

    /// Gives each building not under siege what its own properties heal it,
    /// a second at a time from when it was put on the map, disabled or not
    /// ([buildings#siege-effects]).
    ///
    /// [buildings#siege-effects]: ../../../docs/spec/buildings.toml
    pub(crate) fn regrow(&mut self) {
        for b in 0..self.buildings.len() {
            let building = &self.buildings[b];
            let heals = !building.gone() && building.besieged.is_none();
            // A centre going up has a healing of its own, by its stance
            // ([construction#construct-and-repair]).
            //
            // [construction#construct-and-repair]: ../../../docs/spec/construction.toml
            let centre = self.rules.zones.centres.contains_key(&building.template);
            let rates = match building.constructing && centre {
                true => &self.rules.site_regrowths,
                false => &self.rules.regrowths,
            };
            let rate = rates.get(&building.template);
            let Some(&rate) = rate.filter(|_| heals) else {
                continue;
            };
            if crate::falls_due(self.time, self.step(), building.created, crate::BEAT) {
                self.heal(Target::Building(b), rate, None);
            }
        }
    }

    /// Ends sieges no enemy has kept up, by damage or, for a building, as
    /// a bombarder it remembers ([buildings#under-siege-conditions]), and
    /// puts the centres of contested cities under it. Each looks when it's
    /// due to ([buildings#siege-timing]).
    ///
    /// [buildings#under-siege-conditions]: ../../../docs/spec/buildings.toml
    /// [buildings#siege-timing]: ../../../docs/spec/buildings.toml
    pub(crate) fn lift_sieges(&mut self) {
        let (now, step) = (self.time, self.step());
        let lifts = |besieged: &mut Option<f32>, due: bool| {
            if due && besieged.is_some_and(|until| until <= now) {
                *besieged = None;
            }
        };
        for b in 0..self.buildings.len() {
            let emptied = self.emptied(b);
            let due = crate::falls_due(now, step, self.buildings[b].created, crate::BEAT);
            if !due && !emptied {
                continue;
            }
            self.forget_bombarders(Piece::Building(b));
            let building = &mut self.buildings[b];
            lifts(&mut building.besieged, building.bombarded.is_empty());
            let contested = self.contested(b);
            if contested || self.open_to_intruders(b) {
                let building = &mut self.buildings[b];
                besiege(&mut building.besieged, now);
                building.occupied |= contested;
            }
        }
        self.share_sieges();
        for unit in &mut self.units {
            let due = crate::staggered(now, step, unit.id as usize, crate::BEAT);
            lifts(&mut unit.besieged, due);
        }
    }

    /// What `s` fires `weapon` at: the best it can, armed enemies first,
    /// then what can be captured or destroyed, then the rest, and the
    /// nearest of them; or the one it fired on last as long as it's as good.
    /// A unit whose organization is pursuing an enemy fires on that enemy
    /// first whenever it can.
    fn aim(&self, s: Target, weapon: &Weapon, last: Option<Target>) -> Option<Target> {
        if self.noticed(s).is_some() {
            return self.defend(s, weapon, last);
        }
        let from = self.position(s);
        let quarry = match s {
            Target::Unit(u) => match self.organizations[self.units[u].organization].order {
                Order::Pursue(e) => Some(e),
                _ => None,
            },
            Target::Building(_) => None,
        };
        let of_quarry = |t: Target| quarry == Some(self.piece(t));
        let pursued = self
            .targets()
            .filter(|&t| of_quarry(t) && self.can_hit(s, weapon, t));
        let nearest =
            |a: &Target, b: &Target| self.reach(from, *a).total_cmp(&self.reach(from, *b));
        if let Some(t) = last.filter(|&t| of_quarry(t) && self.can_hit(s, weapon, t)) {
            return Some(t);
        }
        if let Some(t) = pursued.min_by(nearest) {
            return Some(t);
        }
        let best = self
            .targets()
            .filter(|&t| self.can_hit(s, weapon, t))
            .max_by(|&a, &b| {
                self.rank(a)
                    .cmp(&self.rank(b))
                    .then(self.reach(from, b).total_cmp(&self.reach(from, a)))
            })?;
        match last.filter(|&t| self.can_hit(s, weapon, t)) {
            Some(t) if self.rank(t) >= self.rank(best) => Some(t),
            _ => Some(best),
        }
    }

    /// Has each building or unit that defends itself notice, for good, what
    /// comes into its zone that one of its defender weapons could aim at
    /// then: a unit's whole organization. Stepping onto another of the
    /// zone's tiles, or changing sides there, is coming in again, and so is
    /// a unit's zone, laid again round it as it moves, coming to cover the
    /// tile something's on. Noticing anything once the map has loaded wakes
    /// it; the first look stands for the map loading.
    pub(crate) fn notice(&mut self) {
        for b in 0..self.buildings.len() {
            let building = &self.buildings[b];
            let Some(near) = building.fighter.notice else {
                continue;
            };
            // What's there when it stands again comes in afresh.
            if building.gone() {
                self.buildings[b].inside.clear();
                continue;
            }
            let (inside, seen) = self.look_round(Target::Building(b), near, &building.inside);
            let building = &mut self.buildings[b];
            building.inside = inside;
            take_notice(
                &mut building.noticed,
                &mut building.awake,
                self.loaded,
                seen,
            );
        }
        for u in 0..self.units.len() {
            let unit = &self.units[u];
            let near = unit.fighter.as_ref().and_then(|f| f.notice);
            let (Some(defender), Some(near)) = (&unit.defender, near) else {
                continue;
            };
            if !unit.alive() {
                continue;
            }
            let (inside, seen) = self.look_round(Target::Unit(u), near, &defender.inside);
            let Some(defender) = &mut self.units[u].defender else {
                continue;
            };
            defender.inside = inside;
            take_notice(
                &mut defender.noticed,
                &mut defender.awake,
                self.loaded,
                seen,
            );
        }
        self.loaded = true;
    }

    /// What's in the zone of radius `near` round `s` where it stands, by
    /// the tile each is on and whose it is, and of what's come into it
    /// since it held `was`, what one of `s`'s defender weapons could aim
    /// at, by piece.
    fn look_round(
        &self,
        s: Target,
        near: f32,
        was: &BTreeMap<Target, Footing>,
    ) -> (BTreeMap<Target, Footing>, Vec<Piece>) {
        let zone = self.pathing.zone(self.position(s), near);
        let inside = self.footings(&zone);
        let weapons = self.weapons(s);
        // A weapon whose range something modifies also needs the thing
        // within that range, centre to centre.
        let boost = self.effect(s);
        let from = self.position(s);
        let reaches = |w: &Weapon, t: Target| {
            let projectile = w.projectile.is_some() || w.flight.is_some();
            let range = crate::value::boosted_range(w.range, projectile, w.bombard, &boost);
            range == w.range || distance(from, self.position(t)) <= range
        };
        let seen: Vec<Piece> = (inside.iter())
            .filter(|&(t, at)| crate::engagement::came_in(was.get(t), at))
            .filter(|&(&t, _)| {
                (weapons.iter())
                    .any(|w| defends_with(s, w) && self.could_aim(s, w, t) && reaches(w, t))
            })
            .map(|(&t, _)| self.piece(t))
            .collect();
        (inside, seen)
    }

    /// What `s` has noticed, if it defends itself.
    pub(crate) fn noticed(&self, s: Target) -> Option<&[Piece]> {
        match s {
            Target::Building(b) => {
                let building = &self.buildings[b];
                (building.fighter.notice.is_some()).then_some(&building.noticed[..])
            }
            Target::Unit(u) => (self.units[u].defender.as_ref()).map(|d| &d.noticed[..]),
        }
    }

    /// The way a target faces, a unit vector.
    pub(crate) fn facing(&self, t: Target) -> [f32; 2] {
        match t {
            Target::Unit(u) => self.units[u].facing,
            Target::Building(b) => self.buildings[b].facing,
        }
    }

    /// The organization or building a target is, or is in.
    pub(crate) fn piece(&self, t: Target) -> Piece {
        match t {
            Target::Unit(u) => Piece::Organization(self.units[u].organization),
            Target::Building(b) => Piece::Building(b),
        }
    }

    /// The template a target was made from.
    pub(crate) fn target_template(&self, t: Target) -> &Id {
        match t {
            Target::Unit(u) => &self.units[u].template,
            Target::Building(b) => &self.buildings[b].template,
        }
    }

    /// What a building or unit that defends itself fires a weapon on: of what it's
    /// noticed and the weapon can hit, its last target while that's worth
    /// keeping, else the best ranked, nearest first.
    fn defend(&self, s: Target, weapon: &Weapon, last: Option<Target>) -> Option<Target> {
        let from = self.position(s);
        let noticed = self.noticed(s).unwrap_or_default();
        let valid = |t: Target| {
            noticed.contains(&self.piece(t))
                && self.can_hit(s, weapon, t)
                && self.in_arc(s, weapon, t)
                && self.defended_rank(t) > 0
        };
        if let Some(t) = last.filter(|&t| valid(t) && self.defended_rank(t) >= 2) {
            return Some(t);
        }
        let nearer = |a: Target, b: Target| {
            distance(from, self.position(b)).total_cmp(&distance(from, self.position(a)))
        };
        self.targets()
            .filter(|&t| valid(t))
            .max_by(|&a, &b| (self.defended_rank(a).cmp(&self.defended_rank(b))).then(nearer(a, b)))
    }

    /// Whether `s`'s turret for `weapon`, if it has one, can be aimed at
    /// `t`'s centre.
    pub(crate) fn in_arc(&self, s: Target, weapon: &Weapon, t: Target) -> bool {
        self.in_arc_at(s, weapon, self.position(t))
    }

    /// Whether `s`'s turret for `weapon`, if it has one, can be aimed at
    /// `at`.
    pub(crate) fn in_arc_at(&self, s: Target, weapon: &Weapon, at: [f32; 2]) -> bool {
        let (position, facing) = (self.position(s), self.facing(s));
        // A disabled building that fires on still turns its turrets to.
        let turrets = self
            .any_fighter(s)
            .map(|f| &f.turrets[..])
            .unwrap_or_default();
        (weapon.aimed_by.and_then(|i| turrets.get(i)))
            .is_none_or(|turret| crate::in_arc(position, facing, turret, at))
    }

    /// How much a target is worth a defending building's fire before
    /// others; 0 for never.
    fn defended_rank(&self, t: Target) -> u8 {
        let Some(f) = self.fighter(t) else {
            return 0;
        };
        let armed = !f.weapons.is_empty();
        // One in no regiment goes by its arms alone, whatever its own
        // organization is doing.
        if let Target::Unit(u) = t
            && match self.alone(u) {
                true => armed,
                false => self.aggressive(self.units[u].organization),
            }
        {
            return 3;
        }
        match (armed, self.can_be_taken(t)) {
            (true, _) => 2,
            (false, true) => 1,
            (false, false) => 0,
        }
    }

    /// How much a target is worth firing on before others.
    fn rank(&self, t: Target) -> u8 {
        let Some(f) = self.fighter(t) else {
            return 0;
        };
        match (f.weapons.is_empty(), f.capturable || f.destructible) {
            (false, _) => 3,
            (true, true) => 2,
            (true, false) => 1,
        }
    }

    pub(crate) fn can_hit(&self, s: Target, weapon: &Weapon, t: Target) -> bool {
        // What stands on the other is in range, and never too near.
        let near_enough = self
            .gap(s, t)
            .is_none_or(|gap| gap <= weapon.range && !weapon.too_near(gap));
        near_enough && self.can_target(s, weapon, t)
    }

    /// The outline weapons' ranges run to and from, where `t` stands; a
    /// point for what can't fight.
    fn outline(&self, t: Target) -> Obstacle {
        let shape = self.any_fighter(t).map_or(Shape::Point, |f| f.target);
        Obstacle {
            position: self.position(t),
            facing: self.facing(t),
            shape,
            soft: shape,
        }
    }

    /// How far apart `s` and `t` are, edge to edge, for `s` to fire on
    /// `t`; `None` where one stands on the other. Between a rectangle and
    /// anything else, the other counts as the circle round it: of two, a
    /// square beside a rectangle does, else the smaller, or `t` if they're
    /// as big.
    pub(crate) fn gap(&self, s: Target, t: Target) -> Option<f32> {
        gap_between(self.ranged_outline(s), self.ranged_outline(t))
    }

    /// How far apart `s` and `t`'s soft shapes are, edge to edge, as
    /// [`gap`](Self::gap) measures target shapes: what a man closing in
    /// on `t` stops by.
    pub(crate) fn soft_gap(&self, s: Target, t: Target) -> Option<f32> {
        let soft = |t: Target| {
            let mut outline = self.outline(t);
            outline.shape = self.any_fighter(t).map_or(Shape::Point, |f| f.soft);
            outline.soft = outline.shape;
            let square = self.any_fighter(t).is_some_and(|f| f.soft_square);
            (outline, square)
        };
        gap_between(soft(s), soft(t))
    }

    /// As [`gap`](Self::gap), from `s` to the spot `at` on the ground.
    pub(crate) fn gap_to_spot(&self, s: Target, at: [f32; 2]) -> Option<f32> {
        let spot = Obstacle::new(at, [0.0, -1.0], Shape::Point);
        gap_between(self.ranged_outline(s), (spot, false))
    }

    /// `t`'s [`outline`](Self::outline), and whether its target shape is
    /// a square.
    fn ranged_outline(&self, t: Target) -> (Obstacle, bool) {
        let square = self.any_fighter(t).is_some_and(|f| f.target_square);
        (self.outline(t), square)
    }

    /// Whether `weapon` fires on what `t` is, wherever it stands.
    pub(crate) fn can_target(&self, s: Target, weapon: &Weapon, t: Target) -> bool {
        (t != s || weapon.targets.for_friends()) && self.matches(s, &weapon.targets, t)
    }

    /// Whether `t` is still there to fire on and has the target types
    /// `targets` asks for, as `s` sees it.
    pub fn matches(&self, s: Target, targets: &data::Targets, t: Target) -> bool {
        self.fighter(t).is_some() && self.has_types(s, targets, t)
    }

    /// Whether `t` has the target types `targets` asks for, as `s` sees
    /// it, alive or not.
    pub fn has_types(&self, s: Target, targets: &data::Targets, t: Target) -> bool {
        self.any_fighter(t).is_some() && self.reaches(self.user(s), targets, t)
    }

    /// `s` as the user of what it fires.
    pub(crate) fn user(&self, s: Target) -> User {
        User {
            player: self.owner(s),
            thing: Some(s),
        }
    }

    /// What the effects of `weapon` that go to its user, `from` of `by`'s
    /// side, do to it as it's used: before anything else of the use lands,
    /// and as if from its own side.
    fn use_on_user(&self, weapon: &Weapon, (from, by): (Target, u32), hits: &mut Vec<Hit>) {
        let Some(f) = self.any_fighter(from) else {
            return;
        };
        let shelter = self.shelter(from);
        let ground = self.protection(from, &shelter);
        let blow = self.blow(Some(from), Some(weapon), from);
        let healing = self.effect(from).heal;
        for h in weapon.hits.iter().filter(|h| h.on_user) {
            let (amount, morale, kind) = effect_does(h, f, &ground, 1.0, blow);
            hits.push(Hit {
                morale,
                additive: matches!(h.does, Does::Add(_)),
                on_user: true,
                gives: given(h),
                helps: helps(h, 1.0, healing),
                ..Hit::strike(from, amount, by, kind)
            });
        }
    }

    /// Records what a shot fired by `from` of `by`'s side, its use `used`,
    /// landing at `at` and aimed at `t`, or the ground, does to what
    /// it hits: `t`, or for an area shot whatever around `at` the weapon fires on. Each
    /// of its effects that reaches a thing hit is a hit of its own, in the
    /// order the weapon lists them. Gives the things it's applied to: `t`,
    /// or what the area catches.
    fn strike(
        &self,
        weapon: &Weapon,
        at: [f32; 2],
        t: Option<Target>,
        (from, by): (Target, u32),
        used: UseKind,
        hits: &mut Vec<Hit>,
    ) -> Vec<Target> {
        let striker = Striker {
            from: Some(from),
            by,
            base: None,
        };
        self.strike_as(weapon, at, t, striker, used, hits)
    }

    /// Has the unit at `u` hit `t` with `weapon` once.
    #[cfg(test)]
    pub(crate) fn hit_with(&mut self, u: usize, weapon: &Weapon, t: Target) {
        let striker = (Target::Unit(u), self.owner(Target::Unit(u)));
        let mut hits = Vec::new();
        let at = self.position(t);
        self.strike(weapon, at, Some(t), striker, UseKind::Attack, &mut hits);
        self.land_all(hits, &mut Vec::new());
    }

    /// Has `weapon` strike as [`World::strike`] does, for `striker`.
    fn strike_as(
        &self,
        weapon: &Weapon,
        at: [f32; 2],
        t: Option<Target>,
        Striker { from, by, base }: Striker,
        used: UseKind,
        hits: &mut Vec<Hit>,
    ) -> Vec<Target> {
        let user = User {
            player: by,
            thing: from,
        };
        let mut reached = Vec::new();
        if weapon.area <= 0.0 {
            // Centred on its user, it reaches only what's at the user.
            let near = |t: Target, f: &Fighter| {
                let edge = distance(at, self.position(t)) - bounding_radius(f.soft);
                !centred_on_user(weapon) || edge <= 0.0
            };
            if let Some(t) = t.filter(|&t| self.fighter(t).is_some_and(|f| near(t, f))) {
                reached.push((t, 1.0));
            }
        } else {
            let fits = |target| self.reaches(user, &weapon.targets, target);
            let things = self.targetable_circles();
            let caught = caught(at, weapon.area, weapon.max_targets, things, fits);
            reached.extend(caught.into_iter().map(|(t, d)| (t, falloff(weapon, d))));
        }
        // What its user's properties have each of its attacks do besides.
        let extra = match (from, weapon.main_damage().next()) {
            (Some(from), Some(_)) => self.effect(from).extra,
            _ => Vec::new(),
        };
        // Only a direct hit on a wall hurts what's beside it.
        let direct = weapon.area <= 0.0 && weapon.volley_area <= 0.0;
        // One that would refuse it takes its place and gets nothing
        // ([combat#area-passes-over]).
        //
        // [combat#area-passes-over]: ../../../docs/spec/combat.toml
        reached.retain(|&(t, _)| weapon.area <= 0.0 || !self.nothing_to_give(weapon, t));
        let healing = from.map_or(0.0, |s| self.effect(s).heal);
        for &(target, scale) in &reached {
            let beside = match target {
                Target::Building(b) if direct => self.walls_sharing(b),
                _ => Vec::new(),
            };
            let first = hits.len();
            let f = self.fighter(target).expect("targets can fight");
            let shelter = self.shelter(target);
            let ground = self.protection(target, &shelter);
            let blow = Blow {
                base,
                ..self.blow(from, Some(weapon), target)
            };
            let mut struck = false;
            for h in weapon.hits.iter().filter(|h| !h.on_user) {
                if !self.reaches(user, &h.targets, target) {
                    continue;
                }
                struck = true;
                let (amount, morale, kind) = effect_does(h, f, &ground, scale, blow);
                hits.push(Hit {
                    from,
                    used,
                    recharge: weapon.recharge,
                    morale,
                    additive: matches!(h.does, Does::Add(_)),
                    gives: given(h),
                    helps: helps(h, scale, healing),
                    was: Some(self.owner(target)),
                    ..Hit::strike(target, amount, by, kind)
                });
            }
            // Only on what the attack itself hits.
            for d in extra.iter().filter(|_| struck) {
                hits.push(Hit {
                    from,
                    used,
                    recharge: weapon.recharge,
                    additive: true,
                    was: Some(self.owner(target)),
                    ..Hit::strike(target, added(d, f, &ground), by, Some(d.kind.clone()))
                });
            }
            // What it does to the piece it lands on, whatever the others
            // are proof against ([settlements#wall-damage-shared]).
            //
            // [settlements#wall-damage-shared]: ../../../docs/spec/settlements.toml
            for (b, share) in beside {
                let shared: Vec<Hit> = (hits[first..].iter())
                    .filter(|h| h.target == target && h.kind.is_some())
                    .map(|h| Hit {
                        from,
                        used,
                        recharge: h.recharge,
                        additive: h.additive,
                        was: Some(self.buildings[b].owner),
                        ..Hit::strike(Target::Building(b), h.amount * share, by, h.kind.clone())
                    })
                    .collect();
                hits.extend(shared);
            }
        }
        reached.into_iter().map(|(t, _)| t).collect()
    }
}

/// Adds `seen` to `noticed`, leaving out what's on it already, waking what
/// noticed it if the map's `loaded`.
fn take_notice(noticed: &mut Vec<Piece>, awake: &mut bool, loaded: bool, seen: Vec<Piece>) {
    *awake |= loaded && !seen.is_empty();
    for e in seen {
        if !noticed.contains(&e) {
            noticed.push(e);
        }
    }
}

/// Adds an aim for each of `turrets` that `aims` has none for yet,
/// pointing where it starts.
fn fill_turrets(aims: &mut Vec<TurretAim>, turrets: &[Turret]) {
    while let Some(t) = turrets.get(aims.len()) {
        aims.push(TurretAim {
            yaw: wrap(t.start),
            idle: 0.0,
        });
    }
}

/// What a volley reads and changes of what fires it, taken out of it
/// meanwhile.
struct Volley {
    turrets: Vec<TurretAim>,
    fired_ago: Vec<f32>,
    aimed: Vec<Option<Target>>,
    target: Option<Target>,
    shot: Option<(f32, usize)>,
    shot_at: Option<ShotAt>,
    /// What its last shot this tick was applied to, if it fired.
    applied: Option<Vec<Target>>,
}

/// Whether `s` fires `weapon` on its own, at what comes near: a building
/// any but the abilities it's told to use, a unit only its defender's.
pub(crate) fn defends_with(s: Target, weapon: &Weapon) -> bool {
    match s {
        Target::Building(_) => !weapon.performed,
        Target::Unit(_) => weapon.defends,
    }
}

/// Whether `weapon`'s area is round its user rather than where it lands:
/// only one that has an area or can be aimed at the ground can be.
fn centred_on_user(weapon: &Weapon) -> bool {
    weapon.centred_on_user && weapon.aims_at_ground()
}

/// How far apart two outlines are, edge to edge, each with whether it's a
/// square; `None` where one stands on the other.
pub(crate) fn gap_between(
    (from, from_square): (Obstacle, bool),
    (to, to_square): (Obstacle, bool),
) -> Option<f32> {
    // A rectangle before a square before the rest, then the bigger.
    let rank = |o: &Obstacle, square: bool| match o.shape {
        Shape::Rect { .. } if square => 1,
        Shape::Rect { .. } => 2,
        _ => 0,
    };
    let (kept, other) = match (rank(&from, from_square), rank(&to, to_square)) {
        (0, 0) => {
            let apart = distance(from.position, to.position);
            return Some(apart - bounding_radius(from.shape) - bounding_radius(to.shape));
        }
        (a, b) if a < b => (to, from),
        (a, b) if a == b && bounding_radius(to.shape) > bounding_radius(from.shape) => (to, from),
        _ => (from, to),
    };
    let apart = kept.distance(other.position);
    (apart > 0.0).then(|| apart - bounding_radius(other.shape))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::*;

    use std::f32::consts::{PI, TAU};

    use crate::{Piece, Target, World};
    use data::CombatEffect;
    use map::Tile;

    /// A player 2 pillbox at (10, 24), noticing within 20, whose rifle
    /// can't hit aircraft, and unarmed soldiers of two of player 1's
    /// organizations: the first in its zone, the second, of `flags`, far off.
    fn sentry(flags: &[&str]) -> World {
        let mut far = soldier(Vec::new());
        far.flags = flags.iter().map(|&f| Id::from(f)).collect();
        let mut w = battle(&[1, 1], vec![soldier(Vec::new()), far], at_war());
        w.units[1].position = [40.0, 40.0];
        let mut pillbox = building(20, 2, [10.0, 24.0]);
        let mut rifle = rifle(12.0, 10.0);
        rifle.targets.excluded.push(Id::from("air"));
        pillbox.fighter.weapons = vec![rifle];
        pillbox.fighter.notice = Some(20.0);
        with_buildings(w, &[pillbox])
    }

    /// A pillbox south of the siege's soldier, facing it, whose rifle is on
    /// a turret that starts `start` degrees round, turns 90° a second and
    /// aims within `sweep` degrees.
    fn turreted(start: f32, sweep: f32) -> World {
        let mut pillbox = building(20, 2, [10.0, 24.0]);
        pillbox.fighter.weapons = vec![Weapon {
            aimed_by: Some(0),
            ..rifle(12.0, 10.0)
        }];
        pillbox.fighter.notice = Some(20.0);
        pillbox.fighter.turrets = vec![Turret {
            turn_rate: 90f32.to_radians(),
            sweep: sweep.to_radians(),
            start: start.to_radians(),
            reset: None,
            offset: [0.0; 2],
            node: None,
        }];
        let mut w = siege(&[pillbox]);
        w.units[0].fighter = Some(soldier(Vec::new()));
        // Already woken, as if saved so, since the soldier starts in reach.
        w.buildings[0].awake = true;
        w
    }

    #[test]
    fn a_units_on_death_ability_goes_off_as_its_death_has_played() {
        let killed = |length: f32| {
            let mut w = battle(&[1, 2], vec![soldier(vec![]), soldier(vec![])], at_war());
            let death = data::Death {
                ids: "die".into(),
                filter: data::ANY_DAMAGE,
                threshold: 0.0,
                weight: 1.0,
                length,
            };
            w.rules
                .animation_sets
                .insert("soldier".into(), plays(vec![death]));
            // A blast of 10 that reaches the enemy.
            let mut blast = rifle(0.0, 10.0);
            (blast.area, blast.spell) = (100.0, true);
            w.units[0].fighter_mut().on_death = Some(blast);
            w.land(Hit::strike(Target::Unit(0), 1000.0, 2, None));
            let mut healths = vec![w.units[1].health];
            for _ in 0..crate::testing::steps_in(2.0) {
                w.tick();
                healths.push(w.units[1].health);
            }
            healths
        };
        // With no death to play, it goes off as the unit is killed.
        assert!(killed(0.0).iter().all(|&h| h == 90.0));
        // A second's death, and it goes off as that ends, once.
        let healths = killed(1.0);
        let played = crate::testing::steps_in(1.0);
        assert!(healths[..played].iter().all(|&h| h == 100.0), "{healths:?}");
        assert!(
            healths[played + 1..].iter().all(|&h| h == 90.0),
            "{healths:?}"
        );
    }

    #[test]
    fn enemies_in_range_fire_on_each_other_until_one_dies() {
        let mut w = battle(
            &[1, 2],
            vec![
                soldier(vec![rifle(12.0, 30.0)]),
                soldier(vec![rifle(12.0, 20.0)]),
            ],
            at_war(),
        );
        // It engages, then fires.
        w.tick();
        w.tick();
        assert_eq!(w.units[0].target, Some(Target::Unit(1)));
        assert_eq!(w.units[0].health, 80.0);
        assert_eq!(w.units[1].health, 70.0);
        // Every 2s: the second is down to 10 after three volleys and dies
        // to the fourth, while the first has taken 80.
        run(&mut w, 6.0);
        assert!(w.units[0].alive() && !w.units[1].alive());
        assert_eq!(w.units[0].health, 20.0);
        assert!(w.destroyed(1) && !w.destroyed(0));
        assert_eq!(w.units[0].target, None);
        assert_eq!(
            w.apply(
                2,
                crate::Command::Move {
                    organization: 1,
                    to: [0.0, 0.0],
                    facing: None
                }
            ),
            Err(crate::Refused::NotYours)
        );
    }

    #[test]
    fn properties_can_add_damage_to_every_attack() {
        let mut w = battle(
            &[1, 2],
            vec![soldier(vec![rifle(12.0, 30.0)]), soldier(Vec::new())],
            at_war(),
        );
        let zeal = CombatEffect {
            extra: vec![data::Damage {
                kind: Id::from("armor_piercing"),
                amount: 5.0,
            }],
            ..Default::default()
        };
        w.rules.combat_effects.insert(Id::from("zeal"), zeal);
        w.units[0].properties.push(crate::Held {
            property: Id::from("zeal"),
            until: f32::INFINITY,
            by: None,
        });
        (w.units[1].fighter_mut().resists).insert(Id::from("armor_piercing"), 0.2);
        w.tick();
        w.tick();
        // 30, and 5 less a fifth, past no defence.
        assert_eq!(w.units[1].health, 66.0);
    }

    /// `gun` firing a projectile that flies for a second.
    fn lobbed(gun: Weapon) -> Weapon {
        Weapon {
            flight: Some(data::Flight {
                kind: data::FlightKind::Lob,
                speed: 0.0,
                life: 1.0,
            }),
            ..gun
        }
    }

    #[test]
    fn a_projectile_keeps_the_damage_fixed_as_it_was_fired() {
        let sharp = CombatEffect {
            attack: 4.0,
            ..Default::default()
        };
        let mut w = sharpshooter(sharp);
        let gun = &mut w.units[0].fighter.as_mut().unwrap().weapons[0];
        *gun = lobbed(gun.clone());
        run_until(&mut w, 2.0, |w| !w.flying.is_empty());
        assert_eq!(w.flying[0].damage, 14.0);
        // What raised it is gone by the time it lands, and its regiment
        // hits harder: the damage stays, the efficiency is the new one.
        w.rules.combat_effects.clear();
        (w.organizations[0].efficiency, w.rules.efficiency_rates) = (0.75, [0.0; 2]);
        run_until(&mut w, 2.0, |w| !w.landings.is_empty());
        assert_eq!(w.units[1].health, 100.0 - 14.0 * 0.75);
    }

    #[test]
    fn a_projectile_whose_shooter_dies_in_flight_lands_for_its_side() {
        let mut w = battle(
            &[1, 2],
            vec![
                soldier(vec![lobbed(rifle(12.0, 30.0))]),
                soldier(Vec::new()),
            ],
            at_war(),
        );
        w.organizations[0].efficiency = 0.5;
        run_until(&mut w, 2.0, |w| !w.flying.is_empty());
        w.land(Hit::strike(Target::Unit(0), 1000.0, 2, None));
        assert!(!w.units[0].alive());
        run_until(&mut w, 2.0, |w| !w.landings.is_empty());
        // At full strength, its side's hit with no shooter behind it.
        assert_eq!(w.units[1].health, 70.0);
        let struck = w.units[1].struck.unwrap();
        assert_eq!((struck.from, struck.by), (None, 1));
        assert_eq!(w.killer(Some(struck), 2), None);
        assert_eq!(w.landings[0].from, Some(Target::Unit(0)));
    }

    #[test]
    fn projectiles_hit_when_their_flight_ends() {
        // 10 apart at 25 a second takes 0.4s; a life overrides the speed.
        let gun = |life| Weapon {
            flight: Some(data::Flight {
                kind: data::FlightKind::Straight,
                speed: 25.0,
                life,
            }),
            ..rifle(12.0, 30.0)
        };
        let mut w = battle(
            &[1, 2],
            vec![soldier(vec![gun(0.0)]), soldier(vec![gun(1.0)])],
            at_war(),
        );
        // It engages, then fires.
        w.tick();
        w.tick();
        assert_eq!(w.units[0].shot, Some((crate::TICK, 0)));
        assert_eq!((w.units[0].health, w.units[1].health), (100.0, 100.0));
        assert_eq!(w.flying.len(), 2);
        // It lands on the first tick its 0.4s are up.
        let lands = w.flying.iter().map(|p| p.lands).reduce(f32::min).unwrap();
        assert!((lands - (crate::TICK + 0.4)).abs() < 1e-4, "{lands}");
        while w.time < lands {
            w.tick();
        }
        assert_eq!((w.units[0].health, w.units[1].health), (100.0, 100.0));
        w.tick();
        assert_eq!((w.units[0].health, w.units[1].health), (100.0, 70.0));
        let landed = &w.landings[0];
        assert_eq!(
            (landed.time, landed.from, landed.target),
            (
                w.time - crate::TICK,
                Some(Target::Unit(0)),
                ShotAt::Thing(Target::Unit(1))
            )
        );
        assert_eq!(landed.applied, [Target::Unit(1)]);
        // An instant shot's are noted on its shooter; a projectile's aren't.
        assert!(w.units[0].applied.is_empty());
        run(&mut w, 0.6);
        assert_eq!(w.units[0].health, 70.0);
        assert_eq!(w.landings.len(), 2);
    }

    #[test]
    fn a_projectile_does_nothing_to_what_is_no_longer_fit_to_fire_on() {
        let mut shell = rifle(12.0, 30.0);
        shell.flight = Some(data::Flight {
            kind: data::FlightKind::Straight,
            speed: 25.0,
            life: 0.0,
        });
        shell.area = 2.0;
        shell.targets.excluded.push(Id::from("air"));
        let landed = |unfit: fn(&mut Fighter)| {
            let mut w = battle(
                &[1, 2, 2],
                vec![
                    soldier(vec![shell.clone()]),
                    soldier(vec![]),
                    soldier(vec![]),
                ],
                at_war(),
            );
            w.units[2].position = [10.5, 20.0];
            w.tick();
            w.tick();
            assert_eq!(w.flying.len(), 1);
            unfit(w.units[1].fighter_mut());
            run(&mut w, 0.5);
            (w.units[1].health, w.units[2].health)
        };
        assert_eq!(landed(|_| {}), (70.0, 70.0));
        // Neither it nor what's round it is hit.
        assert_eq!(landed(|f| f.targetable = false), (100.0, 100.0));
        assert_eq!(landed(|f| f.flags.push(Id::from("air"))), (100.0, 100.0));
    }

    #[test]
    fn an_enchanting_projectile_does_nothing_to_what_already_holds_what_it_gives() {
        let mut shell = rifle(12.0, 30.0);
        shell.flight = Some(data::Flight {
            kind: data::FlightKind::Straight,
            speed: 25.0,
            life: 0.0,
        });
        shell.enchanting = true;
        let stun = Does::Give {
            property: Id::from("stunned"),
            seconds: 5.0,
        };
        shell.hits.push(hit("", false, stun));
        let mut w = battle(
            &[1, 2],
            vec![soldier(vec![shell]), soldier(vec![])],
            at_war(),
        );
        w.tick();
        w.tick();
        assert_eq!(w.flying.len(), 1);
        // Stunned by another while it flies.
        w.units[1].properties.push(crate::Held {
            property: Id::from("stunned"),
            until: f32::INFINITY,
            by: None,
        });
        run(&mut w, 0.5);
        assert!(w.flying.is_empty());
        assert_eq!(w.units[1].health, 100.0);
        assert!(w.landings[0].applied.is_empty());
    }

    #[test]
    fn a_projectile_aims_at_the_near_edge_and_follows_its_target() {
        let mut shell = rifle(12.0, 30.0);
        let flight = data::Flight {
            kind: data::FlightKind::Straight,
            speed: 4.0,
            life: 0.0,
        };
        shell.flight = Some(flight);
        shell.area = 2.5;
        let mut w = battle(
            &[1, 2, 2],
            vec![soldier(vec![]), soldier(vec![]), soldier(vec![])],
            at_war(),
        );
        w.units[1].fighter_mut().target = Shape::Circle { radius: 2.0 };
        w.units[2].position = [10.0, 18.0];
        let t = Target::Unit(1);
        // 10 off less its radius, at 4 a second.
        let fired = w.launch(
            (Target::Unit(0), 1),
            0,
            &shell,
            flight,
            ShotAt::Thing(t),
            false,
        );
        assert_eq!(fired.at, [10.0, 18.0]);
        assert_eq!(fired.lands, w.time + 2.0);
        w.flying.push(fired);
        // It goes where the target's gone, not where it was aimed.
        w.units[1].position = [10.0, 30.0];
        w.units[1].previous = [10.0, 30.0];
        run(&mut w, 2.1);
        assert!(w.flying.is_empty());
        assert_eq!((w.units[1].health, w.units[2].health), (70.0, 100.0));
        assert_eq!(w.landings[0].at, [10.0, 28.0]);
    }

    #[test]
    fn a_projectile_follows_its_target_dead_while_its_body_lies_there() {
        let mut shell = rifle(12.0, 30.0);
        let flight = data::Flight {
            kind: data::FlightKind::Straight,
            speed: 4.0,
            life: 0.0,
        };
        shell.flight = Some(flight);
        shell.area = 2.5;
        let mut w = battle(
            &[1, 2, 2],
            vec![soldier(vec![]), soldier(vec![]), soldier(vec![])],
            at_war(),
        );
        w.rules.remains.insert("soldier".into(), [10.0, 10.0]);
        w.units[2].position = [10.0, 30.0];
        let t = Target::Unit(1);
        let fired = w.launch(
            (Target::Unit(0), 1),
            0,
            &shell,
            flight,
            ShotAt::Thing(t),
            false,
        );
        w.flying.push(fired);
        // Killed and carried on to fall by the other, it's still aimed at.
        w.units[1].die(w.time);
        w.units[1].position = [10.0, 30.0];
        w.units[1].previous = [10.0, 30.0];
        run(&mut w, 2.6);
        assert!(w.flying.is_empty());
        assert_eq!(w.landings[0].at, [10.0, 30.0]);
        assert_eq!(w.units[2].health, 70.0);
    }

    #[test]
    fn a_projectile_aims_at_a_rectangle_out_by_its_soft_radius_pulled_onto_it() {
        // A house 6 square, its soft square 7, so its soft radius 7/√2.
        let mut house = building(20, 2, [10.0, 25.0]);
        house.fighter.soft = Shape::Rect {
            width: 7.0,
            height: 7.0,
        };
        let mut w = siege(&[house]);
        let t = Target::Building(0);
        let out = 3.5 * std::f32::consts::SQRT_2;
        let near = |a: [f32; 2], b: [f32; 2]| distance(a, b) < 1e-4;
        // From 10 across and 20 up: out along that line to x 10 + out/√5,
        // then down onto the top edge. Neither the corner nearest the
        // shooter (13, 28) nor where the line crosses the edge (11.5, 28).
        let aimed = w.aim_on(t, [20.0, 45.0]);
        assert!(near(aimed, [10.0 + out / 5f32.sqrt(), 28.0]), "{aimed:?}");
        // Turned 45°, straight up reaches past the corner, so takes it.
        let s = std::f32::consts::FRAC_1_SQRT_2;
        w.buildings[0].facing = [s, s];
        let aimed = w.aim_on(t, [10.0, 45.0]);
        assert!(near(aimed, [10.0, 25.0 + 3.0 * 2f32.sqrt()]), "{aimed:?}");
    }

    #[test]
    fn bombs_fall_at_the_speed_of_what_drops_them() {
        let flight = data::Flight {
            kind: data::FlightKind::Bomb,
            speed: 25.0,
            life: 0.0,
        };
        let bomb = Weapon {
            flight: Some(flight),
            ..rifle(12.0, 30.0)
        };
        let mut w = battle(&[1, 2], vec![soldier(vec![bomb.clone()])], at_war());
        // 10 to the spot at 5 a second, not the bomb's own 25.
        w.units[0].speed = 5.0;
        let aimed = ShotAt::Ground([10.0, 20.0]);
        let dropped = w.launch((Target::Unit(0), 1), 0, &bomb, flight, aimed, false);
        assert_eq!(dropped.lands, w.time + 2.0);
        // A shell flies at its own speed, whatever its firer's.
        let shell = data::Flight {
            kind: data::FlightKind::Lob,
            ..flight
        };
        let fired = w.launch((Target::Unit(0), 1), 0, &bomb, shell, aimed, false);
        assert!((fired.lands - (w.time + 0.4)).abs() < 1e-4);
        // Dropped by what's standing still, a bomb never lands.
        w.units[0].speed = 0.0;
        let dropped = w.launch((Target::Unit(0), 1), 0, &bomb, flight, aimed, false);
        assert_eq!(dropped.lands, f32::INFINITY);
        assert_eq!(dropped.at, [10.0, 20.0]);
        // Nor is it led after a target on the move.
        let soldiers = vec![soldier(vec![bomb.clone()]), soldier(Vec::new())];
        let mut w = battle(&[1, 2], soldiers, at_war());
        w.units[0].speed = 0.0;
        let on = ShotAt::Thing(Target::Unit(1));
        let dropped = w.launch((Target::Unit(0), 1), 0, &bomb, flight, on, false);
        let before = dropped.at;
        w.units[1].previous = [w.units[1].position[0] - 1.0, w.units[1].position[1]];
        w.flying.push(dropped);
        w.follow_targets();
        assert_eq!(w.flying[0].at, before);
    }

    #[test]
    fn efficiency_scales_main_damage_and_vorpal_ignores_defense() {
        let mut tank = soldier(Vec::new());
        tank.defense = 6.0;
        let rifle = main_damage(&rifle(12.0, 12.0));
        let hit = |blow| damage(&rifle, &tank, &[], 1.0, blow);
        let halved = Blow {
            efficiency: 0.5,
            ..Default::default()
        };
        // 12 * 0.5 - 6 is nothing, so the least.
        assert_eq!(hit(halved), 1.0);
        let vorpal = Blow {
            vorpal: true,
            ..halved
        };
        assert_eq!(hit(vorpal), 6.0);
        // What lowers it takes it no lower than 1.
        let feeble = Blow {
            attack: -20.0,
            vorpal: true,
            ..Default::default()
        };
        assert_eq!(hit(feeble), 1.0);
    }

    #[test]
    fn lowered_defense_and_attack_stop_at_one() {
        let mut tank = soldier(Vec::new());
        tank.defense = 6.0;
        let rifle = main_damage(&rifle(12.0, 12.0));
        let hit = |tank: &Fighter, blow| damage(&rifle, tank, &[], 1.0, blow);
        let exposed = Blow {
            defense: -10.0,
            ..Default::default()
        };
        assert_eq!(hit(&tank, exposed), 11.0);
        tank.defense = 0.5;
        assert_eq!(hit(&tank, exposed), 11.5);
        // `AV_MELEE` or `AV_RANGED` goes in unheld, then `AV` holds at 1.
        tank.defense = 0.0;
        let blunted = Blow {
            efficiency: 3.0,
            reach: -11.5,
            attack: -0.2,
            ..Default::default()
        };
        assert_eq!(hit(&tank, blunted), 1.5);
        let dulled = Blow {
            reach: 2.0,
            attack: -20.0,
            ..Default::default()
        };
        assert_eq!(
            hit(
                &tank,
                Blow {
                    efficiency: 3.0,
                    ..dulled
                }
            ),
            3.0
        );
        // `ModifierAttributeClampAdd` is where both hold.
        tank.defense = 6.0;
        let clamped = |clamp| Blow { clamp, ..exposed };
        assert_eq!(hit(&tank, clamped(4.0)), 8.0);
        assert_eq!(hit(&tank, clamped(10.0)), 6.0);
    }

    /// Player 1's rifleman of a regiment hitting at half strength, whose
    /// kind is `sharp`, and player 2's unarmed one 10 off.
    fn sharpshooter(sharp: CombatEffect) -> World {
        let mut w = battle(
            &[1, 2],
            vec![soldier(vec![rifle(12.0, 10.0)]), soldier(Vec::new())],
            at_war(),
        );
        w.organizations[0].efficiency = 0.5;
        w.rules.kinds.insert("soldier".into(), kind(&["sharp"]));
        w.rules.combat_effects.insert("sharp".into(), sharp);
        w
    }

    #[test]
    fn melee_and_ranged_attack_raise_only_their_own_attacks() {
        let sharp = CombatEffect {
            attack: 1.0,
            melee: 5.0,
            ranged: 3.0,
            ..Default::default()
        };
        let w = sharpshooter(sharp);
        let mut gun = w.units[0].fighter.as_ref().unwrap().weapons[0].clone();
        let blow = |gun: &Weapon| w.blow(Some(Target::Unit(0)), Some(gun), Target::Unit(1));
        let raise = |gun: &Weapon| (blow(gun).reach, blow(gun).attack);
        assert_eq!(raise(&gun), (5.0, 1.0));
        assert_eq!(blow(&gun).efficiency, 0.5);
        gun.projectile = Some(Id::from("bullet"));
        assert_eq!(raise(&gun), (3.0, 1.0));
        // A spell hits at full strength; a special operation adds nothing.
        gun.spell = true;
        assert_eq!(blow(&gun).efficiency, 1.0);
        assert_eq!(w.blow(None, None, Target::Unit(1)), Blow::default());
    }

    #[test]
    fn recharge_time_multipliers_change_the_rate_of_fire() {
        let shots = |recharge: f32| {
            let mut w = sharpshooter(CombatEffect {
                recharge,
                ..Default::default()
            });
            w.organizations[0].efficiency = 1.0;
            run(&mut w, 4.0);
            ((100.0 - w.units[1].health) / 10.0).round()
        };
        // Every 2s, then every 1s, then every 4s.
        assert_eq!(shots(0.0), 2.0);
        assert_eq!(shots(1.0), 4.0);
        assert_eq!(shots(-0.5), 1.0);
    }

    #[test]
    fn a_buildings_properties_raise_its_defense() {
        let mut w = siege(&[building(9, 2, [10.0, 20.0])]);
        w.rules.kinds.insert("house".into(), kind(&["walls"]));
        let walls = CombatEffect {
            defense: 3.0,
            ..Default::default()
        };
        w.rules.combat_effects.insert("walls".into(), walls);
        let b = Target::Building(0);
        assert_eq!(w.blow(Some(Target::Unit(0)), None, b).defense, 3.0);
        assert_eq!(w.defense(b), Some((3.0, 0.0)));
    }

    #[test]
    fn a_buildings_properties_raise_its_attacks() {
        let mut w = siege(&[building(9, 2, [10.0, 20.0])]);
        w.buildings[0].fighter.weapons = vec![rifle(12.0, 20.0)];
        let figures = |w: &World| w.attack(Target::Building(0), 0);
        assert_eq!(figures(&w), Some((20.0, 20.0)));
        assert_eq!(w.attack(Target::Building(0), 1), None);
        w.rules.kinds.insert("house".into(), kind(&["drilled"]));
        let drilled = CombatEffect {
            attack: 2.0,
            melee: 3.0,
            ..Default::default()
        };
        w.rules.combat_effects.insert("drilled".into(), drilled);
        // The rifle fires no projectile, so its melee bonus counts.
        assert_eq!(figures(&w), Some((25.0, 20.0)));
        // Each hit gets the bonus, as each is dealt.
        let mut twice = rifle(12.0, 20.0);
        twice.hits.push(twice.hits[0].clone());
        w.buildings[0].fighter.weapons = vec![twice];
        assert_eq!(figures(&w), Some((50.0, 40.0)));
    }

    #[test]
    fn a_buildings_health_scales_with_its_properties_keeping_its_share() {
        let mut w = siege(&[building(9, 2, [40.0, 40.0])]);
        w.buildings[0].health = 50.0;
        let stout = CombatEffect {
            health: 0.5,
            ..Default::default()
        };
        w.rules.combat_effects.insert("stout".into(), stout);
        w.give(Piece::Building(0), "stout".into(), 1.0);
        w.tick();
        assert_eq!(w.building_max_health(0), 150.0);
        assert_eq!(w.buildings[0].health, 75.0);
        run(&mut w, 2.0);
        assert_eq!(w.building_max_health(0), 100.0);
        assert_eq!(w.buildings[0].health, 50.0);
    }

    /// A rifleman of player 1 facing an unarmed soldier of player 2 10 to
    /// his north, whose regiment fights in a formation of its own, with
    /// his rifle on a turret turning `turn` degrees a second and starting
    /// `start` degrees round, or on none.
    fn taking_places(turret: Option<(f32, f32)>) -> World {
        let mut rifle = rifle(12.0, 10.0);
        let mut fighter = soldier(Vec::new());
        if let Some((turn, start)) = turret {
            rifle.aimed_by = Some(0);
            fighter.turrets = vec![Turret {
                turn_rate: turn.to_radians(),
                sweep: TAU,
                start: start.to_radians(),
                reset: None,
                offset: [0.0; 2],
                node: None,
            }];
        }
        fighter.weapons = vec![rifle];
        let mut w = battle(&[1, 2], vec![fighter, soldier(Vec::new())], at_war());
        let r = &mut w.organizations[0];
        r.formations.push(map::Formation {
            id: "wide".into(),
            offsets: vec![[0.0, 0.0]],
            aggressive: true,
            organized: true,
            herding: false,
        });
        r.combat = Some(1);
        w
    }

    #[test]
    fn units_stop_where_they_stand_to_fire_and_walk_on_once_the_use_is_over() {
        let mut w = taking_places(None);
        // Off its place, to the west.
        w.units[0].position = [8.0, 10.0];
        let fighter = w.units[0].fighter_mut();
        fighter.weapons[0].choice.lasts = 1.0;
        run_until(&mut w, 1.0, |w| w.units[1].health == 90.0);
        // On its way to its place, it fired at once.
        assert!(w.units[0].moving());
        let at = w.units[0].position;
        run(&mut w, 0.9);
        assert_eq!(w.units[0].position, at);
        // Its rifle still recharging, it walks on.
        run(&mut w, 0.5);
        assert_ne!(w.units[0].position, at);
    }

    #[test]
    fn units_with_turrets_stop_where_they_stand_while_the_turret_turns() {
        let mut w = taking_places(Some((90.0, 180.0)));
        // Off its place, to the west.
        w.units[0].position = [8.0, 10.0];
        run_until(&mut w, 1.0, |w| w.units[0].using.is_some());
        assert!(w.units[0].moving());
        let (at, from) = (w.units[0].position, w.time);
        run_until(&mut w, 3.0, |w| {
            assert_eq!(w.units[0].position, at);
            w.units[1].health == 90.0
        });
        // Facing its place to the east, the turret has a quarter turn to make.
        assert!(w.time - from >= 0.9);
    }

    #[test]
    fn a_units_turret_points_at_its_target_before_the_attack_starts() {
        // Turned to face behind, it takes 2 seconds to come round.
        let mut w = taking_places(Some((90.0, 180.0)));
        w.organizations[0].combat = None;
        run(&mut w, 1.5);
        assert_eq!(w.units[1].health, 100.0);
        run(&mut w, 1.0);
        assert_eq!(w.units[1].health, 90.0);
        assert_eq!(w.units[0].turrets[0].yaw, 0.0);
        // Only the turret turned.
        assert_eq!(w.units[0].facing, [0.0, 1.0]);
    }

    #[test]
    fn a_use_whose_target_leaves_the_arc_plays_out_without_a_shot() {
        let mut w = taking_places(Some((90.0, 0.0)));
        w.organizations[0].combat = None;
        let fighter = w.units[0].fighter_mut();
        fighter.turrets[0].sweep = PI;
        fighter.weapons[0].choice.lasts = 1.0;
        // Pointing 80° right, at a target 80° left: nearly 2 seconds round.
        w.units[0].turrets = vec![TurretAim {
            yaw: -80f32.to_radians(),
            idle: 0.0,
        }];
        let [x, y] = w.units[0].position;
        let left = 80f32.to_radians();
        let at = [x - 10.0 * libm::sinf(left), y + 10.0 * libm::cosf(left)];
        w.units[1].position = at;
        put_organization(&mut w, 1, at);
        run(&mut w, 0.5);
        assert!(w.units[0].using.is_some());
        // Behind it, out of the turret's arc though still in range: the
        // turret follows it round.
        let behind = [x, y - 10.0];
        w.units[1].position = behind;
        put_organization(&mut w, 1, behind);
        run_until(&mut w, 3.0, |w| w.units[0].using.is_none());
        // The shot didn't go off, so the rifle's still charged, but the
        // use plays out.
        assert!(w.units[0].shot.is_none() && w.ready(0, 0));
        assert_eq!(w.units[0].used_till, w.time + 1.0 - crate::TICK);
        run(&mut w, 3.0);
        assert_eq!(w.units[1].health, 100.0);
    }

    /// Orders the organization at `r` to run to `to`.
    fn run_to(w: &mut World, r: usize, to: [f32; 2]) {
        let order = crate::Command::Run {
            organization: r,
            to,
            facing: None,
        };
        w.apply(1, order).unwrap();
    }

    #[test]
    fn setting_off_drops_a_use_whose_shot_hasnt_gone_off() {
        let mut w = turning_to_use(0.0);
        run_to(&mut w, 0, [30.0, 10.0]);
        // It sets off at its regiment's next look.
        run_until(&mut w, 2.0, |w| w.units[0].moving());
        assert!(w.units[0].using.is_none());
        // The turret stays where it had got to, and the rifle charged.
        let yaw = w.units[0].turrets[0].yaw;
        assert!(yaw != 0.0);
        run(&mut w, 3.0);
        assert_eq!(w.units[0].turrets[0].yaw, yaw);
        assert!(w.units[0].shot.is_none() && w.ready(0, 0));
        assert_eq!(w.units[1].health, 100.0);
    }

    #[test]
    fn setting_off_doesnt_wait_for_a_use_to_play_out() {
        let mut w = taking_places(None);
        w.organizations[0].combat = None;
        let fighter = w.units[0].fighter_mut();
        fighter.weapons[0].choice.lasts = 5.0;
        run_until(&mut w, 1.0, |w| w.units[1].health == 90.0);
        let at = w.units[0].position;
        run_to(&mut w, 0, [30.0, 10.0]);
        // It sets off at its regiment's next look, the use far from over.
        run_until(&mut w, 2.0, |w| w.units[0].position != at);
    }

    /// [`taking_places`], standing, its rifle's attack a second long with
    /// its key point half-way through.
    fn aiming_first() -> World {
        let mut w = taking_places(None);
        w.organizations[0].combat = None;
        let mut sets = crate::testing::plays(Vec::new());
        sets[0].lengths.insert("attack1".into(), 1.0);
        sets[0].keys.insert("attack1".into(), 0.5);
        w.rules.animation_sets.insert("soldier".into(), sets);
        let weapon = &mut w.units[0].fighter_mut().weapons[0];
        weapon.animation = Some("attack1".into());
        weapon.choice.lasts = 1.0;
        run_until(&mut w, 1.0, |w| w.units[0].attack.is_some());
        w
    }

    #[test]
    fn a_shot_goes_off_at_its_animations_key_point() {
        let mut w = aiming_first();
        let attack = w.units[0].attack.unwrap();
        assert_eq!(attack.ends, attack.started + 1.0);
        assert_eq!(attack.on, ShotAt::Thing(Target::Unit(1)));
        assert!(w.units[0].shot.is_none() && w.ready(0, 0));
        run_until(&mut w, 1.0, |w| w.units[1].health == 90.0);
        assert_eq!(w.units[0].shot, Some((attack.started + 0.5, 0)));
        assert!(!w.ready(0, 0));
        assert_eq!(w.units[0].used_till, attack.ends);
        assert_eq!(w.units[0].attack, Some(attack));
        // It recharges from the attack's start, so its shots are a recharge
        // apart.
        let recharge = w.units[0].fighter_mut().weapons[0].recharge;
        assert!(recharge > 1.0);
        run_until(&mut w, recharge + 1.0, |w| w.units[1].health == 80.0);
        let (again, _) = w.units[0].shot.unwrap();
        assert!((again - (attack.started + 0.5 + recharge)).abs() <= crate::TICK);
    }

    #[test]
    fn a_target_that_gets_out_of_reach_by_the_key_point_is_still_hit() {
        let mut w = aiming_first();
        w.units[1].position = [10.0, 60.0];
        put_organization(&mut w, 1, [10.0, 60.0]);
        run(&mut w, 0.75);
        assert_eq!(w.units[1].health, 90.0);
    }

    #[test]
    fn a_target_no_longer_matching_at_the_key_point_isnt_hit() {
        let mut w = aiming_first();
        let attack = w.units[0].attack.unwrap();
        let weapon = &mut w.units[0].fighter_mut().weapons[0];
        weapon.targets.required.push(Id::from("vehicle"));
        run(&mut w, 0.75);
        assert!(w.units[0].shot.is_none() && w.ready(0, 0));
        // The use plays out all the same.
        assert!(w.units[0].in_use(w.time) && w.units[0].using.is_none());
        assert_eq!(w.units[0].attack, Some(attack));
        assert_eq!(w.units[1].health, 100.0);
    }

    #[test]
    fn setting_off_before_the_key_point_cuts_the_attack_short() {
        let mut w = aiming_first();
        // Long enough that it's sure to have set off by then.
        w.units[0].using.as_mut().unwrap().due = Some(w.time + 3.0);
        run_to(&mut w, 0, [30.0, 10.0]);
        run_until(&mut w, 2.0, |w| w.units[0].moving());
        assert!(!w.units[0].in_use(w.time));
        assert_eq!(w.units[0].attack.unwrap().ends, f32::INFINITY);
        run(&mut w, 3.0);
        assert!(w.units[0].shot.is_none() && w.ready(0, 0));
        assert_eq!(w.units[1].health, 100.0);
    }

    #[test]
    fn a_unit_killed_before_the_key_point_never_fires() {
        let mut w = aiming_first();
        let now = w.time;
        w.units[0].die(now);
        run(&mut w, 1.0);
        assert!(w.units[0].shot.is_none());
        assert_eq!(w.units[1].health, 100.0);
    }

    /// [`taking_places`], standing, its turret turned to face behind, and
    /// half a second into turning round to its target.
    fn turning_to_use(area: f32) -> World {
        let mut w = taking_places(Some((90.0, 180.0)));
        w.organizations[0].combat = None;
        let fighter = w.units[0].fighter_mut();
        fighter.weapons[0].area = area;
        run(&mut w, 0.5);
        assert!(w.units[0].using.is_some());
        w
    }

    #[test]
    fn a_target_dying_as_the_turret_turns_stops_it_and_the_use_goes_on() {
        let mut w = turning_to_use(0.0);
        let ticks = w.time;
        w.units[1].die(ticks);
        let yaw = w.units[0].turrets[0].yaw;
        w.tick();
        assert_eq!(w.units[0].turrets[0].yaw, yaw);
        assert!(w.units[0].using.is_none());
        // Nothing fired at the ground for a weapon that can't be.
        assert!(w.units[0].shot.is_none() && w.ready(0, 0));
    }

    #[test]
    fn a_target_dying_as_the_turret_turns_leaves_its_body_to_fire_on() {
        let mut w = turning_to_use(2.0);
        let ticks = w.time;
        w.units[1].die(ticks);
        w.tick();
        assert_eq!(w.units[0].shot, Some((w.time - crate::TICK, 0)));
    }

    #[test]
    fn a_shot_is_tested_again_as_it_goes_off() {
        let mut w = taking_places(None);
        let (s, t) = (Target::Unit(0), Target::Unit(1));
        let on = ShotAt::Thing(t);
        let mut weapon = rifle(12.0, 10.0);
        let started = [10.0, 21.0];
        assert_eq!(w.shot_at(s, &weapon, on, started), Some(ShotAt::Thing(t)));
        // However far it's got by now.
        w.units[1].position = [10.0, 30.0];
        assert_eq!(w.shot_at(s, &weapon, on, started), Some(on));
        // An enchanting one doesn't on what already holds what it gives.
        let stunned = Id::from("stunned");
        let mut stunner = weapon.clone();
        stunner.enchanting = true;
        let stun = Does::Give {
            property: stunned.clone(),
            seconds: 5.0,
        };
        stunner.hits.push(hit("", false, stun));
        assert_eq!(w.shot_at(s, &stunner, on, started), Some(on));
        w.units[1].properties.push(crate::Held {
            property: stunned,
            until: f32::INFINITY,
            by: None,
        });
        assert_eq!(w.shot_at(s, &stunner, on, started), None);
        // Dead, it's the ground under the body for what can be fired there.
        w.units[1].position = [10.0, 20.0];
        let ticks = w.time;
        w.units[1].die(ticks);
        assert_eq!(w.shot_at(s, &weapon, on, started), None);
        weapon.volley_area = 2.0;
        let body = Some(ShotAt::Ground([10.0, 20.0]));
        assert_eq!(w.shot_at(s, &weapon, on, started), body);
        // Gone from the map, it's where it stood as the use started.
        w.units[1].left = Some(crate::Left::Disbanded(ticks));
        let (volley, at_spot) = (weapon.clone(), Some(ShotAt::Ground(started)));
        assert_eq!(w.shot_at(s, &volley, on, started), at_spot);
        weapon.volley_area = 0.0;
        weapon.target_location = true;
        assert_eq!(w.shot_at(s, &weapon, on, started), at_spot);
    }

    #[test]
    fn a_unit_without_a_turret_faces_its_target_at_once_as_the_attack_starts() {
        let mut w = taking_places(None);
        w.organizations[0].combat = None;
        run_until(&mut w, 1.0, |w| w.units[1].health == 90.0);
        // Turned away, turning only a radian a second on the move.
        (w.units[0].facing, w.units[0].turn_radius) = ([0.0, -1.0], 2.0);
        run_until(&mut w, 2.5, |w| {
            let fired = w.units[1].health == 80.0;
            assert!(fired || w.units[0].facing == [0.0, -1.0]);
            fired
        });
        assert_eq!(w.units[1].health, 80.0);
        assert!(near(w.units[0].facing, [0.0, 1.0]));
        // So does one that can't move.
        (w.units[0].facing, w.units[0].speed_max) = ([1.0, 0.0], 0.0);
        assert!(w.turn_to_use(0, 0, w.units[1].position));
        assert!(near(w.units[0].facing, [0.0, 1.0]));
    }

    #[test]
    fn a_unit_with_a_turret_that_cant_turn_faces_its_target_within_the_arc() {
        // Never turning but aiming anywhere, it's the man that turns.
        let mut w = taking_places(Some((0.0, 0.0)));
        w.organizations[0].combat = None;
        w.units[0].facing = [1.0, 0.0];
        run_until(&mut w, 1.0, |w| w.units[1].health == 90.0);
        assert!(near(w.units[0].facing, [0.0, 1.0]));
        // Sweeping nothing, it aims only along its start from where the
        // man faces as he stands.
        let mut w = taking_places(Some((90.0, 0.0)));
        w.organizations[0].combat = None;
        w.units[0].fighter_mut().turrets[0].sweep = 0.0;
        w.units[0].facing = [1.0, 0.0];
        run(&mut w, 2.0);
        assert_eq!(w.units[1].health, 100.0);
        // Turned to it, it takes the enemy on once that comes onto
        // another tile of its zone.
        w.units[0].facing = [0.0, 1.0];
        let at = w.units[1].position;
        shift(&mut w, 1, [at[0], at[1] - 2.0]);
        run_until(&mut w, 1.0, |w| w.units[1].health == 90.0);
    }

    #[test]
    fn weapons_hold_fire_on_friends_what_they_exclude_and_what_is_out_of_range() {
        let mut tank = soldier(vec![rifle(12.0, 30.0)]);
        tank.flags = vec![Id::from("tank")];
        // 1 and 3 are allies, 2 a tank the rifles can't hurt, so can't
        // engage, and 4 out of the rifles' range.
        let mut w = battle(
            &[1, 3, 2, 2],
            vec![
                soldier(vec![rifle(12.0, 30.0)]),
                soldier(vec![rifle(12.0, 30.0)]),
                tank,
                soldier(Vec::new()),
            ],
            at_war(),
        );
        run(&mut w, 10.0);
        assert_eq!(w.units[2].health, 100.0);
        assert_eq!(w.units[3].health, 100.0);
        // The tank's own rifle has no such limit.
        assert!(!w.units[1].alive());
    }

    #[test]
    fn defence_then_resistance_soften_hits() {
        let mut tank = soldier(Vec::new());
        tank.defense = 6.0;
        tank.resists = [(Id::from("gunfire"), 0.6)].into();
        // (12 - 6) * 0.4
        assert!(
            (damage(
                &main_damage(&rifle(12.0, 12.0)),
                &tank,
                &[],
                1.0,
                Blow::default()
            ) - 2.4)
                .abs()
                < 1e-5
        );
        assert_eq!(
            damage(
                &main_damage(&rifle(12.0, 5.0)),
                &tank,
                &[],
                1.0,
                Blow::default()
            ),
            1.0
        );
        assert!(
            (damage(
                &main_damage(&rifle(12.0, 50.0)),
                &tank,
                &[],
                0.5,
                Blow::default()
            ) - 7.6)
                .abs()
                < 1e-5
        );
    }

    #[test]
    fn area_shots_fall_off_toward_their_edge() {
        let shell = Weapon {
            area: 6.0,
            full_within: 2.0,
            edge_damage: 0.5,
            ..rifle(30.0, 40.0)
        };
        assert_eq!(falloff(&shell, 1.0), 1.0);
        assert_eq!(falloff(&shell, 4.0), 0.75);
        assert_eq!(falloff(&shell, 6.0), 0.5);
    }

    #[test]
    fn area_shots_hit_only_what_their_weapon_fires_on() {
        let shell = || Weapon {
            area: 6.0,
            full_within: 2.0,
            edge_damage: 0.5,
            ..rifle(30.0, 40.0)
        };
        // A friend 2 from where the shell lands, on an enemy within the
        // control range.
        let mut w = battle(
            &[1, 1, 2],
            vec![
                soldier(vec![shell()]),
                soldier(Vec::new()),
                soldier(Vec::new()),
            ],
            at_war(),
        );
        w.units[1].position = [10.0, 23.0];
        w.units[2].position = [10.0, 25.0];
        // It engages, then fires.
        w.tick();
        w.tick();
        assert_eq!(w.units[1].health, 100.0);
        assert_eq!(w.units[2].health, 60.0);
        assert_eq!(w.units[0].applied, [Target::Unit(2)]);
        // An enemy near enough for the shell to reach back to what fired it.
        let mut w = battle(
            &[1, 2],
            vec![soldier(vec![shell()]), soldier(Vec::new())],
            at_war(),
        );
        w.units[1].position = [10.0, 12.0];
        w.tick();
        w.tick();
        assert_eq!(w.units[0].health, 100.0);
        assert_eq!(w.units[1].health, 60.0);
    }

    #[test]
    fn buildings_fire_from_their_edge() {
        // The soldier's 14 from its middle, out of the rifle's 12, but 11
        // from its edge.
        let mut pillbox = building(20, 2, [10.0, 24.0]);
        pillbox.fighter.weapons = vec![rifle(12.0, 10.0)];
        let mut w = siege(&[pillbox]);
        w.units[0].fighter = Some(soldier(Vec::new()));
        w.tick();
        assert_eq!(w.buildings[0].target, Some(Target::Unit(0)));
        assert_eq!(w.units[0].health, 90.0);
    }

    #[test]
    fn defenders_fire_only_on_what_they_noticed_but_wherever_it_goes() {
        // The soldier's 14 from its middle, so out of the 10 it notices
        // within, though in its rifle's 12 from its edge.
        let mut pillbox = building(20, 2, [10.0, 24.0]);
        pillbox.fighter.weapons = vec![rifle(12.0, 10.0)];
        pillbox.fighter.notice = Some(10.0);
        let mut w = siege(&[pillbox]);
        w.units[0].fighter = Some(soldier(Vec::new()));
        run(&mut w, 3.0);
        assert_eq!(w.units[0].health, 100.0);
        w.units[0].position = [10.0, 16.0];
        w.tick();
        assert_eq!(w.buildings[0].noticed, [Piece::Organization(0)]);
        assert_eq!(w.units[0].health, 90.0);
        // Spotting and firing on an enemy isn't being under siege; being
        // hit by one is.
        assert!(w.buildings[0].besieged.is_none());
        assert!(w.units[0].besieged.is_some());
        w.units[0].position = [10.0, 10.0];
        run(&mut w, 2.0);
        assert_eq!(w.units[0].health, 80.0);
    }

    #[test]
    fn defenders_leave_alone_what_the_map_placed_near_them() {
        let mut w = sentry(&["infantry"]);
        run(&mut w, 5.0);
        assert_eq!(w.buildings[0].noticed, [Piece::Organization(0)]);
        assert!(!w.buildings[0].awake);
        assert!(w.buildings[0].target.is_none());
        assert_eq!(w.units[0].health, 100.0);
    }

    #[test]
    fn defenders_woken_fire_on_what_they_noticed_as_the_map_loaded() {
        let mut w = sentry(&["infantry"]);
        run(&mut w, 2.0);
        assert!(!w.buildings[0].awake);
        // The second soldier walking in wakes it, and it fires on the
        // first, nearer.
        w.units[1].position = [10.0, 40.0];
        w.tick();
        assert!(w.buildings[0].awake);
        assert_eq!(
            w.buildings[0].noticed,
            [Piece::Organization(0), Piece::Organization(1)]
        );
        assert_eq!(w.buildings[0].target, Some(Target::Unit(0)));
        assert_eq!(w.units[0].health, 90.0);
    }

    #[test]
    fn defenders_wake_for_what_the_map_placed_coming_back() {
        let mut w = sentry(&["infantry"]);
        run(&mut w, 1.0);
        w.units[0].position = [40.0, 40.0];
        run(&mut w, 1.0);
        assert!(!w.buildings[0].awake);
        w.units[0].position = [10.0, 10.0];
        w.tick();
        assert!(w.buildings[0].awake);
        assert_eq!(w.units[0].health, 90.0);
    }

    #[test]
    fn defenders_wake_for_what_changes_sides_near_them() {
        let mut w = sentry(&["infantry"]);
        w.organizations[0].owner = 2;
        run(&mut w, 1.0);
        assert!(w.buildings[0].noticed.is_empty());
        w.organizations[0].owner = 1;
        w.tick();
        assert!(w.buildings[0].awake);
        assert_eq!(w.units[0].health, 90.0);
    }

    #[test]
    fn defenders_notice_what_becomes_a_target_only_once_it_steps() {
        let mut w = sentry(&["infantry"]);
        let air = vec![Id::from("air")];
        w.units[0].fighter_mut().flags = air;
        run(&mut w, 1.0);
        w.units[0].fighter_mut().flags = vec![Id::from("infantry")];
        run(&mut w, 1.0);
        assert!(w.buildings[0].noticed.is_empty());
        assert!(!w.buildings[0].awake);
        w.units[0].position = [10.0, 12.0];
        w.tick();
        assert_eq!(w.buildings[0].noticed, [Piece::Organization(0)]);
        assert!(w.buildings[0].awake);
    }

    #[test]
    fn captured_defenders_notice_their_new_enemies_only_once_they_step() {
        let mut w = sentry(&["infantry"]);
        w.organizations[0].owner = 2;
        run(&mut w, 1.0);
        w.buildings[0].owner = 1;
        run(&mut w, 1.0);
        assert!(w.buildings[0].noticed.is_empty());
        assert!(!w.buildings[0].awake);
        w.units[0].position = [10.0, 12.0];
        w.tick();
        assert_eq!(w.buildings[0].noticed, [Piece::Organization(0)]);
        assert!(w.buildings[0].awake);
    }

    #[test]
    fn defenders_saved_awake_fire_on_what_the_map_placed() {
        let w = sentry(&["infantry"]);
        let mut pillbox = building(21, 2, [10.0, 24.0]);
        pillbox.fighter = w.buildings[0].fighter.clone();
        pillbox.awake = true;
        let mut w = battle(&[1], vec![soldier(Vec::new())], at_war());
        w = with_buildings(w, &[pillbox]);
        w.tick();
        assert!(w.buildings[0].awake);
        assert_eq!(w.units[0].health, 90.0);
    }

    #[test]
    fn defenders_wake_only_for_what_their_weapons_can_aim_at() {
        let mut w = sentry(&["air"]);
        run(&mut w, 1.0);
        w.units[1].position = [10.0, 40.0];
        run(&mut w, 2.0);
        assert_eq!(w.buildings[0].noticed, [Piece::Organization(0)]);
        assert!(!w.buildings[0].awake);
        assert_eq!(w.units[0].health, 100.0);
    }

    #[test]
    fn defenders_notice_only_within_a_range_something_modifies() {
        let mut w = sentry(&["infantry"]);
        w.buildings[0].fighter.weapons[0].bombard = true;
        w.rules.kinds.insert("house".into(), kind(&["sights"]));
        let sights = CombatEffect {
            bombard_range: -5.0,
            ..Default::default()
        };
        w.rules.combat_effects.insert("sights".into(), sights);
        run(&mut w, 1.0);
        // In its zone, 16 from its centre, beyond the 7 it reaches, as is
        // the other man 14 off.
        w.units[1].position = [10.0, 40.0];
        run(&mut w, 1.0);
        assert!(w.buildings[0].noticed.is_empty());
        w.units[1].position = [10.0, 30.0];
        w.tick();
        assert_eq!(w.buildings[0].noticed, [Piece::Organization(1)]);
    }

    #[test]
    fn defenders_dont_notice_what_stands_inside_their_weapons_min_range() {
        let mut w = sentry(&["infantry"]);
        w.buildings[0].fighter.weapons[0].min_range = 10.0;
        run(&mut w, 1.0);
        // 2 from its edge, too near for its rifle.
        w.units[1].position = [10.0, 29.0];
        run(&mut w, 1.0);
        assert_eq!(w.buildings[0].noticed, [Piece::Organization(0)]);
        assert!(!w.buildings[0].awake);
        // 13 from it, still in its zone.
        w.units[1].position = [10.0, 40.0];
        w.tick();
        assert_eq!(
            w.buildings[0].noticed,
            [Piece::Organization(0), Piece::Organization(1)]
        );
        assert!(w.buildings[0].awake);
    }

    #[test]
    fn defenders_rank_a_unit_in_no_regiment_by_its_arms_alone() {
        let mut w = siege(&[]);
        let r = owned_truck(&mut w, 2, [10.0, 30.0]);
        let truck = Target::Unit(w.organizations[r].units[0]);
        assert_eq!(w.defended_rank(truck), 1);
        // Its organization aggressive, it is still unarmed.
        w.organizations[r].formations[0].aggressive = true;
        assert!(w.aggressive(r));
        assert_eq!(w.defended_rank(truck), 1);
    }

    #[test]
    fn defenders_never_fire_on_unarmed_things_that_cant_be_taken() {
        let mut pillbox = building(20, 2, [10.0, 24.0]);
        pillbox.fighter.weapons = vec![rifle(12.0, 10.0)];
        pillbox.fighter.notice = Some(8.0);
        pillbox.awake = true;
        // Oil tanks, in reach.
        let mut tanks = building(21, 1, [10.0, 33.0]);
        tanks.fighter.flags.push(Id::from("invulnerable"));
        let mut w = siege(&[pillbox, tanks]);
        run(&mut w, 2.0);
        assert_eq!(w.buildings[0].noticed, [Piece::Building(1)]);
        assert_eq!(w.buildings[1].health, 100.0);
        // Nor on what can't be destroyed and can't be captured yet.
        w.buildings[1].fighter.flags.clear();
        w.buildings[1].fighter.destructible = false;
        w.buildings[1].fighter.capturable = true;
        w.buildings[1].constructing = true;
        run(&mut w, 2.0);
        assert_eq!(w.buildings[1].health, 100.0);
        w.buildings[1].constructing = false;
        run(&mut w, 2.0);
        assert!(w.buildings[1].health < 100.0);
    }

    /// Player 2's ship at (10, 10), on water where `water` says a tile is,
    /// whose one weapon, reaching 20, is its defender's, noticing within
    /// 15; and unarmed soldiers of player 1's, one for each of `soldiers`,
    /// standing there.
    fn battleship(water: impl Fn(Tile) -> bool, soldiers: &[[f32; 2]]) -> World {
        let gun = Weapon {
            defends: true,
            ..rifle(20.0, 10.0)
        };
        let mut ship = soldier(vec![gun]);
        ship.notice = Some(15.0);
        let mut owners = vec![2];
        let mut fighters = vec![ship];
        for _ in soldiers {
            owners.push(1);
            fighters.push(soldier(Vec::new()));
        }
        let mut w = battle(&owners, fighters, at_war());
        for (u, &at) in soldiers.iter().enumerate() {
            w.units[u + 1].position = at;
        }
        let side = w.pathing.side as i32;
        for y in 0..side {
            for x in 0..side {
                if water(Tile::new(x, y)) {
                    w.pathing.set(Tile::new(x, y), map::Domain::Naval);
                }
            }
        }
        w.units[0].domain = map::Domain::Naval;
        // It's to go where it's sent, not after what it meets.
        w.organizations[0].formations[0].aggressive = false;
        w
    }

    #[test]
    fn a_units_defender_weapons_fire_on_their_own_and_dont_stop_it() {
        // `combat#defender-on-a-unit`
        let mut w = battleship(|_| true, &[[10.0, 20.0]]);
        run(&mut w, 1.0);
        // What the map placed in its zone is noticed but left alone, and
        // its own choice of ability passes its defender's by.
        let defender = |w: &World| w.units[0].defender.clone().unwrap();
        assert_eq!(defender(&w).noticed, [Piece::Organization(1)]);
        assert!(!defender(&w).awake);
        assert_eq!(w.units[1].health, 100.0);
        w.apply(
            2,
            crate::Command::Move {
                organization: 0,
                to: [30.0, 10.0],
                facing: None,
            },
        )
        .unwrap();
        w.plan_pending();
        // Its zone laid again round it as it moves doesn't bring in what
        // stood in it already.
        run(&mut w, 1.0);
        assert!(!defender(&w).awake);
        w.units[1].position = [10.0, 22.0];
        w.tick();
        assert!(defender(&w).awake);
        assert_eq!(w.units[1].health, 90.0);
        assert_eq!(defender(&w).shot.map(|(_, i)| i), Some(0));
        assert!(w.building_engaging(1));
        let at = w.units[0].position;
        run(&mut w, 2.0);
        assert_eq!(w.units[1].health, 80.0);
        assert!(w.units[0].position[0] > at[0] + 1.0);
        assert_eq!((w.units[0].shot, w.units[0].target), (None, None));
    }

    #[test]
    fn a_unit_whose_defender_the_map_saved_awake_fires_on_what_the_map_placed() {
        // `combat#idle-until-woken`
        let w = battleship(|_| true, &[[10.0, 20.0]]);
        let mut ship = member(2, [10.0, 10.0], 2.0);
        (ship.fighter, ship.awake) = (w.units[0].fighter.clone(), true);
        let mut man = member(4, [10.0, 20.0], 2.0);
        man.fighter = Some(soldier(Vec::new()));
        let organizations = [
            organization(1, "squad", 2, ship),
            organization(3, "squad", 1, man),
        ];
        let water = map::Pathing::uniform(40, map::Domain::Naval);
        let mut w = World::from_organizations(at_war(), water, &organizations);
        w.tick();
        assert!(w.units[0].defender.as_ref().unwrap().awake);
        assert_eq!(w.units[1].health, 90.0);
    }

    #[test]
    fn a_unit_never_chooses_its_defenders_weapons_itself() {
        // `combat#defender-component`
        let mut w = battleship(|_| true, &[[10.0, 20.0]]);
        w.organizations[0].formations[0].aggressive = true;
        run(&mut w, 3.0);
        assert!(!w.units[0].defender.as_ref().unwrap().awake);
        assert_eq!((w.units[0].shot, w.units[1].health), (None, 100.0));
    }

    #[test]
    fn a_regiment_engages_nothing_its_defenders_weapons_alone_are_for() {
        // `combat#unit-defender-guns-apart`: neither what comes into its
        // zone nor what hits it.
        let mut w = battleship(|_| true, &[[10.0, 20.0]]);
        w.organizations[0].formations[0].aggressive = true;
        run(&mut w, 1.0);
        assert!(w.organizations[0].engaged.is_empty());
        w.units[1].fighter = Some(soldier(vec![rifle(20.0, 10.0)]));
        w.units[1].fired_ago = vec![f32::INFINITY];
        // Armed, the man takes the ship on as he steps onto another tile.
        shift(&mut w, 1, [12.0, 20.0]);
        run(&mut w, 2.0);
        assert!(w.units[0].health < 100.0);
        assert!(w.organizations[0].engaged.is_empty());
    }

    #[test]
    fn a_regiment_engages_nothing_it_runs_into_with_its_defenders_weapons_alone() {
        // `combat#unit-defender-guns-apart`: with no zone to come into.
        let mut w = battleship(|_| true, &[[10.0, 12.0]]);
        w.organizations[0].formations[0].aggressive = true;
        w.organizations[0].control_range = 0.0;
        w.apply(
            2,
            crate::Command::Move {
                organization: 0,
                to: [10.0, 30.0],
                facing: None,
            },
        )
        .unwrap();
        w.plan_pending();
        run_until(&mut w, 5.0, |w| w.units[0].position[1] > 12.0);
        assert!(w.units[0].position[1] > 12.0);
        assert!(w.organizations[0].engaged.is_empty());
    }

    #[test]
    fn attack_orders_go_by_the_weapons_a_unit_uses_itself() {
        // `combat#unit-defender-guns-apart`: an enemy only the guns are
        // for can't be attacked, by the regiment or its unit alone.
        let mut w = battleship(|_| true, &[[10.0, 20.0]]);
        assert_eq!(
            w.apply(
                2,
                crate::Command::Pursue {
                    organization: 0,
                    enemy: Piece::Organization(1),
                    unit: None
                }
            ),
            Err(crate::Refused::Unable)
        );
        assert!(!w.attack_alone(0, Target::Unit(1)));
        // Yet it's armed for what ranks it as a target.
        assert_eq!(w.defended_rank(Target::Unit(0)), 2);
    }

    #[test]
    fn a_lone_unit_whose_own_weapons_all_bombard_has_no_attack() {
        // `combat#unit-defender-guns-apart`: a battleship's guns give it
        // none.
        let w = battleship(|_| true, &[]);
        let mut ship = w.units[0].fighter.clone().unwrap();
        ship.weapons.insert(0, mortar(40.0));
        let mut m = member(2, [10.0, 10.0], 2.0);
        m.fighter = Some(ship);
        let organizations = [organization(1, "soldier", 2, m)];
        let water = map::Pathing::uniform(40, map::Domain::Naval);
        let w = World::from_organizations(at_war(), water, &organizations);
        assert!(w.lone(0));
        assert!(w.only_bombards(0));
    }

    #[test]
    fn a_units_defender_weapons_bombard_only_as_their_ability_says() {
        // `combat#defender-on-a-unit`: as a building's, whatever its
        // regiment's doing.
        let mut w = battleship(|_| true, &[]);
        w.organizations[0].task.bombarding = true;
        let gun = w.weapons(Target::Unit(0))[0].clone();
        assert!(!w.bombards(Target::Unit(0), &gun));
        let shell = Weapon {
            bombard: true,
            ..gun.clone()
        };
        assert!(w.bombards(Target::Unit(0), &shell));
        let own = Weapon {
            defends: false,
            ..gun
        };
        assert!(w.bombards(Target::Unit(0), &own));
    }

    #[test]
    fn a_units_defender_zone_moves_with_it_and_stops_at_the_shore() {
        // `combat#defender-on-a-unit`: the first soldier is on land beside
        // the water, the second on the water out of the zone.
        let water = |t: Tile| t.x < 10;
        let mut w = battleship(water, &[[24.0, 10.0], [10.0, 50.0]]);
        run(&mut w, 1.0);
        w.units[1].position = [24.0, 12.0];
        run(&mut w, 1.0);
        let defender = |w: &World| w.units[0].defender.clone().unwrap();
        assert!(defender(&w).noticed.is_empty());
        // Coming near the second, it notices it, which wakes it.
        w.apply(
            2,
            crate::Command::Move {
                organization: 0,
                to: [10.0, 40.0],
                facing: None,
            },
        )
        .unwrap();
        w.plan_pending();
        run_until(&mut w, 20.0, |w| !defender(w).noticed.is_empty());
        assert_eq!(defender(&w).noticed, [Piece::Organization(2)]);
        assert!(defender(&w).awake);
        run_until(&mut w, 1.0, |w| w.units[2].health < 100.0);
        assert_eq!(w.units[1].health, 100.0);
    }

    #[test]
    fn defending_turrets_turn_to_their_target_before_firing() {
        // Pointing 90° off the soldier, it takes a second to turn.
        let mut w = turreted(90.0, 360.0);
        run(&mut w, 0.5);
        assert!((w.buildings[0].turrets[0].yaw - 45f32.to_radians()).abs() < 1e-4);
        assert_eq!(w.buildings[0].target, Some(Target::Unit(0)));
        run(&mut w, 0.4);
        assert_eq!(w.units[0].health, 100.0);
        run(&mut w, 0.2);
        assert_eq!(w.units[0].health, 90.0);
        assert_eq!(w.buildings[0].turrets[0].yaw, 0.0);
    }

    #[test]
    fn defending_turrets_fire_only_within_their_arc() {
        // 35° either side of its start, to its left: the soldier's ahead.
        let mut w = turreted(90.0, 70.0);
        run(&mut w, 3.0);
        assert!(w.buildings[0].noticed.is_empty());
        assert_eq!(w.units[0].health, 100.0);
        assert_eq!(w.buildings[0].turrets[0].yaw, 90f32.to_radians());
        // Facing -y, its left is +x.
        w.units[0].position = [20.0, 22.0];
        run(&mut w, 1.0);
        assert_eq!(w.buildings[0].noticed, [Piece::Organization(0)]);
        assert!(w.units[0].health < 100.0);
        // Back ahead of it, the soldier's out of the arc and left be.
        w.units[0].position = [10.0, 14.0];
        let health = w.units[0].health;
        run(&mut w, 10.0);
        assert_eq!(w.units[0].health, health);
    }

    #[test]
    fn disabled_defending_turrets_still_fire_only_within_their_arc() {
        let mut w = turreted(90.0, 70.0);
        w.units[0].position = [20.0, 22.0];
        run(&mut w, 1.0);
        assert!(w.units[0].health < 100.0);
        w.buildings[0].state = State::Disabled;
        w.units[0].position = [10.0, 14.0];
        let health = w.units[0].health;
        run(&mut w, 10.0);
        assert_eq!(w.units[0].health, health);
    }

    #[test]
    fn defending_turrets_turn_back_once_idle_long_enough() {
        let mut w = turreted(90.0, 360.0);
        w.buildings[0].fighter.turrets[0].reset = Some(1.0);
        run(&mut w, 1.1);
        assert_eq!(w.units[0].health, 90.0);
        // Out of reach it's left with nothing to turn to, a second after it
        // last turned to fire.
        w.units[0].position = [10.0, 0.0];
        run(&mut w, 0.5);
        assert_eq!(w.buildings[0].turrets[0].yaw, 0.0);
        run(&mut w, 2.0);
        assert_eq!(w.buildings[0].turrets[0].yaw, 90f32.to_radians());
    }

    #[test]
    fn turrets_hold_while_their_weapon_recharges() {
        let mut w = turreted(0.0, 360.0);
        w.buildings[0].fighter.weapons[0].recharge = 3.0;
        w.tick();
        assert_eq!(w.units[0].health, 90.0);
        // Moved to its left (and walking back), it waits for the rifle,
        // then turns.
        w.units[0].position = [18.0, 24.0];
        run(&mut w, 2.0);
        assert_eq!(w.buildings[0].turrets[0].yaw, 0.0);
        run(&mut w, 1.1);
        assert!(w.buildings[0].turrets[0].yaw > 0.0);
        assert_eq!(w.units[0].health, 90.0);
        run(&mut w, 1.0);
        assert_eq!(w.units[0].health, 80.0);
    }

    #[test]
    fn weapons_sharing_a_turret_each_turn_it() {
        // Two rifles on one turret turn it 90° in half a second, not one.
        let mut w = turreted(90.0, 360.0);
        let rifle = w.buildings[0].fighter.weapons[0].clone();
        w.buildings[0].fighter.weapons.push(rifle);
        w.buildings[0].fired_ago.push(f32::INFINITY);
        run(&mut w, 0.4);
        assert_eq!(w.units[0].health, 100.0);
        run(&mut w, 0.2);
        assert_eq!(w.buildings[0].turrets[0].yaw, 0.0);
        assert_eq!(w.units[0].health, 80.0);
    }

    #[test]
    fn turrets_that_never_turn_fire_only_in_line() {
        let mut w = turreted(90.0, 360.0);
        w.buildings[0].fighter.turrets[0].turn_rate = 0.0;
        run(&mut w, 3.0);
        assert_eq!(w.units[0].health, 100.0);
        assert_eq!(w.buildings[0].turrets[0].yaw, 90f32.to_radians());
        // Straight ahead of one pointing ahead.
        let mut w = turreted(0.0, 360.0);
        w.buildings[0].fighter.turrets[0].turn_rate = 0.0;
        w.tick();
        assert_eq!(w.units[0].health, 90.0);
    }

    #[test]
    fn turrets_aim_from_their_offset() {
        let turret = Turret {
            turn_rate: 1.0,
            sweep: TAU,
            start: 0.0,
            reset: None,
            offset: [0.0, 2.0],
            node: None,
        };
        let mut w = siege(&[building(20, 2, [0.0, 0.0])]);
        w.buildings[0].facing = [0.0, 1.0];
        let b = &w.buildings[0];
        // Two to the left of the building's middle is -x when facing +y.
        assert_eq!(b.yaw_to(&turret, [-2.0, 5.0]), Some(0.0));
        assert_eq!(b.yaw_to(&turret, [-2.0, 0.0]), None);
        let right = b.yaw_to(&turret, [0.0, 0.0]).unwrap();
        assert!((right + PI / 2.0).abs() < 1e-6);
    }

    #[test]
    fn ranges_run_between_units_edges() {
        // 14 apart, out of the rifles' 12 until each reaches 1 from its
        // middle.
        let mut w = battle(
            &[1, 2],
            vec![soldier(vec![rifle(12.0, 30.0)]), soldier(Vec::new())],
            at_war(),
        );
        w.units[1].position = [10.0, 24.0];
        w.tick();
        assert_eq!(w.units[1].health, 100.0);
        for u in &mut w.units {
            u.fighter_mut().target = Shape::Circle { radius: 1.0 };
        }
        w.tick();
        assert_eq!(w.units[1].health, 70.0);
        // Too near once the gap is no more than the least it fires at.
        let weapon = Weapon {
            min_range: 12.0,
            ..rifle(20.0, 30.0)
        };
        let (s, t) = (Target::Unit(0), Target::Unit(1));
        assert!(!w.can_hit(s, &weapon, t));
        w.units[1].position = [10.0, 24.5];
        assert!(w.can_hit(s, &weapon, t));
    }

    #[test]
    fn ranges_take_what_meets_a_rectangle_as_the_circle_round_it() {
        // A house 6 square, its edge 12 from a soldier's middle.
        let mut w = siege(&[building(20, 2, [10.0, 25.0])]);
        let (s, t) = (Target::Unit(0), Target::Building(0));
        assert_eq!(w.gap(s, t), Some(12.0));
        // The soldier as a rectangle 2 by 4: the circle through its
        // corners, whichever fires.
        w.units[0].fighter_mut().target = Shape::Rect {
            width: 2.0,
            height: 4.0,
        };
        let round = libm::hypotf(2.0, 4.0) / 2.0;
        assert!((w.gap(s, t).unwrap() - (12.0 - round)).abs() < 1e-5);
        assert_eq!(w.gap(s, t), w.gap(t, s));
        // Standing on it is in range of everything.
        w.units[0].position = [10.0, 24.0];
        assert_eq!(w.gap(s, t), None);
        let weapon = Weapon {
            min_range: 5.0,
            ..rifle(1.0, 30.0)
        };
        assert!(w.can_hit(s, &weapon, t));
    }

    #[test]
    fn a_shot_from_on_top_of_its_target_is_never_too_near() {
        let mut w = siege(&[building(20, 2, [10.0, 25.0])]);
        let (s, t) = (Target::Unit(0), Target::Building(0));
        w.units[0].position = [10.0, 24.0];
        let mut weapon = Weapon {
            min_range: 5.0,
            ..rifle(1.0, 30.0)
        };
        weapon.targets.excluded.clear();
        assert_eq!(
            w.shot_at(s, &weapon, ShotAt::Thing(t), [10.0, 25.0]),
            Some(ShotAt::Thing(t))
        );
    }

    #[test]
    fn ranges_to_the_ground_run_from_the_firers_edge() {
        // A house 6 square, a spot 12 from its middle.
        let mut w = siege(&[building(20, 2, [10.0, 25.0])]);
        let (s, b) = (Target::Unit(0), Target::Building(0));
        assert_eq!(w.gap_to_spot(b, [10.0, 37.0]), Some(9.0));
        assert_eq!(w.gap_to_spot(b, [10.0, 26.0]), None);
        assert_eq!(w.gap_to_spot(s, [10.0, 22.0]), Some(12.0));
        w.units[0].fighter_mut().target = Shape::Circle { radius: 1.5 };
        assert_eq!(w.gap_to_spot(s, [10.0, 22.0]), Some(10.5));
    }

    #[test]
    fn area_shots_hit_no_more_than_their_most_the_nearest_first() {
        let shell = Weapon {
            area: 6.0,
            max_targets: 2,
            ..rifle(30.0, 40.0)
        };
        let mut w = battle(
            &[1, 2, 2, 2],
            vec![
                soldier(vec![shell]),
                soldier(Vec::new()),
                soldier(Vec::new()),
                soldier(Vec::new()),
            ],
            at_war(),
        );
        w.units[1].position = [10.0, 25.0];
        w.units[2].position = [14.0, 25.0];
        w.units[3].position = [7.0, 25.0];
        w.units[0].target = Some(Target::Unit(1));
        // It engages, then fires.
        w.tick();
        w.tick();
        let health: Vec<f32> = w.units[1..].iter().map(|u| u.health).collect();
        assert_eq!(health, [60.0, 100.0, 60.0]);
    }

    #[test]
    fn ranges_keep_a_rectangle_before_a_bigger_square() {
        let mut hall = building(20, 2, [10.0, 10.0]);
        hall.fighter.target_square = true;
        let mut shed = building(21, 2, [10.0, 25.0]);
        shed.fighter.target = Shape::Rect {
            width: 2.0,
            height: 4.0,
        };
        let w = siege(&[hall, shed]);
        // To the shed's wall 13 off, less the circle round the hall.
        let (hall, shed) = (Target::Building(0), Target::Building(1));
        let round = libm::hypotf(6.0, 6.0) / 2.0;
        assert!((w.gap(hall, shed).unwrap() - (13.0 - round)).abs() < 1e-5);
        assert_eq!(w.gap(hall, shed), w.gap(shed, hall));
    }

    #[test]
    fn organizations_answer_fire_only_from_nearer_than_their_operational_range() {
        let mut w = battle(
            &[1, 2],
            vec![
                soldier(vec![rifle(12.0, 1.0)]),
                soldier(vec![rifle(40.0, 10.0)]),
            ],
            at_war(),
        );
        // The rifleman's regiment is engaged from further off.
        w.organizations[1].operational_range = 50.0;
        engage(&mut w, 1, vec![Piece::Organization(0)]);
        w.units[1].position = [10.0, 44.0];
        put_organization(&mut w, 1, [10.0, 44.0]);
        let shot_from_44 = w.clone();
        w.tick();
        assert!(w.units[0].health < 100.0);
        assert!(w.organizations[0].engaged.is_empty());
        w.units[1].position = [10.0, 43.9];
        run(&mut w, 2.0);
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
        // Its regiment's own position near enough is enough, wherever the
        // man who fired stands.
        let mut w = shot_from_44;
        put_organization(&mut w, 1, [10.0, 40.0]);
        w.tick();
        assert_eq!(w.organizations[0].engaged, [Piece::Organization(1)]);
    }

    #[test]
    fn area_shots_hurt_their_own_sides_buildings_where_their_targets_match() {
        let mut house = building(20, 1, [10.0, 20.0]);
        house.fighter.health = 100.0;
        let mut w = siege(&[house]);
        w.buildings[0].health = 100.0;
        let blast = Weapon {
            area: 6.0,
            targets: data::Targets {
                required: vec![Id::from("building")],
                excluded: Vec::new(),
            },
            ..rifle(30.0, 40.0)
        };
        let mut hits = Vec::new();
        let s = Target::Unit(0);
        w.strike(
            &blast,
            [10.0, 20.0],
            None,
            (s, 1),
            UseKind::Attack,
            &mut hits,
        );
        w.land_all(hits, &mut Vec::new());
        assert_eq!(w.buildings[0].health, 60.0);
        // But one made at it while another side's spares it once its own
        // side has taken it over.
        let mut hits = Vec::new();
        w.buildings[0].owner = 2;
        w.strike(
            &blast,
            [10.0, 20.0],
            None,
            (s, 1),
            UseKind::Attack,
            &mut hits,
        );
        w.buildings[0].owner = 1;
        w.land_all(hits, &mut Vec::new());
        assert_eq!(w.buildings[0].health, 60.0);
    }

    #[test]
    fn area_shots_reach_the_circle_round_a_targets_soft_shape() {
        let shell = Weapon {
            area: 6.0,
            ..rifle(30.0, 40.0)
        };
        // A bystander 7 from where the shell lands.
        let mut w = battle(
            &[1, 2, 2],
            vec![
                soldier(vec![shell]),
                soldier(Vec::new()),
                soldier(Vec::new()),
            ],
            at_war(),
        );
        w.units[1].position = [10.0, 25.0];
        w.units[2].position = [17.0, 25.0];
        w.units[0].target = Some(Target::Unit(1));
        // It engages, then fires.
        w.tick();
        w.tick();
        assert_eq!((w.units[1].health, w.units[2].health), (60.0, 100.0));
        w.units[2].fighter_mut().soft = Shape::Rect {
            width: 2.0,
            height: 2.0,
        };
        run(&mut w, 2.0);
        assert_eq!((w.units[1].health, w.units[2].health), (20.0, 60.0));
    }

    #[test]
    fn range_reaches_to_a_buildings_edge() {
        // Its middle is 14 off, out of the rifle's 12, but its edge 11.
        let mut w = siege(&[building(20, 2, [10.0, 24.0])]);
        // It engages, then fires.
        w.tick();
        w.tick();
        assert_eq!(w.units[0].target, Some(Target::Building(0)));
        assert_eq!(w.buildings[0].health, 70.0);
    }

    #[test]
    fn only_enemies_hits_take_morale() {
        let mut w = battle(
            &[1, 3],
            vec![soldier(Vec::new()), soldier(Vec::new())],
            at_war(),
        );
        w.rules.morale_values.insert("soldier".into(), 50.0);
        w.refigure_morale(0, true);
        let hit = |by| Hit {
            from: Some(Target::Unit(1)),
            morale: 0.75,
            ..Hit::strike(Target::Unit(0), 1.0, by, None)
        };
        // Player 3 is player 1's ally.
        w.land(hit(3));
        assert_eq!(w.organizations[0].morale, 50.0);
        w.land(hit(2));
        assert_eq!(w.organizations[0].morale, 50.0 - 0.75);
    }

    #[test]
    fn a_contested_citys_centre_is_under_siege_without_being_hurt() {
        // `buildings#under-siege-conditions`
        let w = battle(&[1, 2], vec![soldier(vec![]), soldier(vec![])], at_war());
        let mut centre = building(30, 1, [15.0, 15.0]);
        centre.zone = Some(15.0);
        let mut w = with_buildings(w, &[centre]);
        rate(&mut w, "soldier", 10.0);
        run(&mut w, 1.1);
        assert!(w.buildings[0].besieged.is_some());
        // Outweighed, the enemy contests nothing.
        w.units[1].health /= 2.0;
        run(&mut w, 1.1);
        assert!(w.buildings[0].besieged.is_none());
        w.units[1].health *= 2.0;
        run_until(&mut w, 1.1, |w| w.buildings[0].besieged.is_some());
        assert!(w.buildings[0].besieged.is_some());
        // Nor does anyone once they've all gone, which it sees at once, even
        // the moment after it came under siege.
        for unit in &mut w.units {
            unit.position = [200.0, 200.0];
        }
        w.lift_sieges();
        assert!(w.buildings[0].besieged.is_none());
        assert_eq!(w.buildings[0].health, w.buildings[0].max_health());
    }

    #[test]
    fn enemy_damage_keeps_a_building_under_siege_for_a_while() {
        let mut w = siege(&[building(20, 2, [10.0, 24.0])]);
        // It engages, then fires.
        w.tick();
        w.tick();
        assert!(w.buildings[0].besieged.is_some());
        // Out of range from then on.
        w.units[0].position = [10.0, -20.0];
        run(&mut w, 6.5);
        assert!(w.buildings[0].besieged.is_some());
        run(&mut w, 1.5);
        assert_eq!(w.buildings[0].health, 70.0);
        assert!(w.buildings[0].besieged.is_none());
    }

    #[test]
    fn sabotage_takes_a_buildings_supply_for_a_minute_once_at_a_time() {
        let mut w = siege(&[building(20, 2, [10.0, 24.0])]);
        w.rules
            .supplies
            .insert(Id::from("house"), crate::testing::supply(20.0, false, 0.0));
        (w.rules.supply_effects).insert(
            Id::from("sabotage"),
            crate::testing::effect(-100.0, 0.0, false, &[]),
        );
        let gives = Does::Give {
            property: Id::from("sabotage"),
            seconds: 60.0,
        };
        let rifle = &mut w.units[0].fighter_mut().weapons[0];
        rifle.hits.push(hit("", false, gives));
        // It engages, then fires.
        w.tick();
        w.tick();
        // Given as the last tick began, for 60 seconds.
        let until = w.buildings[0].properties[0].until;
        assert_eq!(until, w.time - crate::TICK + 60.0);
        assert_eq!(w.supply_range(0), Some(-80.0));
        run(&mut w, 1.0);
        assert!(w.buildings[0].supply.zone.is_none());
        // Sabotage while sabotaged neither adds nor starts the minute again.
        let health = w.buildings[0].health;
        run(&mut w, 10.0);
        assert!(w.buildings[0].health < health - 30.0);
        assert_eq!(w.buildings[0].properties.len(), 1);
        assert_eq!(w.buildings[0].properties[0].until, until);
    }

    #[test]
    fn only_an_attacks_hit_takes_a_building() {
        let brought_down = |used: UseKind, owner: u32| {
            let mut bunker = building(20, owner, [10.0, 40.0]);
            bunker.fighter.capturable = true;
            let mut w = siege(&[bunker]);
            w.land(Hit {
                from: Some(Target::Unit(0)),
                used,
                ..Hit::strike(Target::Building(0), 1e6, 1, None)
            });
            let b = &w.buildings[0];
            (b.owner, b.state, b.health)
        };
        assert_eq!(brought_down(UseKind::Attack, 2).0, 1);
        // Anything else leaves it in use with 1 health, still its owner's
        // (`buildings#not-captured-at-no-health`).
        for used in [UseKind::Bombardment, UseKind::Reaction] {
            let left = brought_down(used, 2);
            assert_eq!(left, (2, State::Standing, 1.0), "{used:?}");
        }
        // As does an attack of its own side's.
        let left = brought_down(UseKind::Attack, 1);
        assert_eq!(left, (1, State::Standing, 1.0));
    }

    #[test]
    fn a_captured_building_stays_under_siege_until_its_last_blow_is_old() {
        let fallen = |capturable: bool| {
            let mut bunker = building(20, 2, [10.0, 40.0]);
            bunker.fighter.capturable = capturable;
            bunker.fighter.destructible = true;
            let mut w = siege(&[bunker]);
            w.land(Hit {
                from: Some(Target::Unit(0)),
                used: UseKind::Attack,
                ..Hit::strike(Target::Building(0), 1e6, 1, None)
            });
            w
        };
        let mut w = fallen(true);
        assert_eq!(w.buildings[0].owner, 1);
        assert!(w.buildings[0].besieged.is_some());
        let from = w.time;
        run_until(&mut w, 20.0, |w| w.buildings[0].besieged.is_none());
        assert!((7.0..=8.1).contains(&(w.time - from)));
        // Destroyed instead, it's over at once.
        let w = fallen(false);
        assert!(matches!(w.buildings[0].state, State::Destroyed(_)));
        assert!(w.buildings[0].besieged.is_none());
    }

    #[test]
    fn a_bombarder_under_orders_keeps_a_building_under_siege_longer() {
        let besieged = |ordered: bool| {
            let mut w = siege(&[building(20, 2, [10.0, 40.0])]);
            w.rules.supply_rules.bombard_timeout = 1.0;
            w.organizations[0].task.bombarding = ordered;
            w.land(Hit {
                from: Some(Target::Unit(0)),
                used: UseKind::Bombardment,
                recharge: 10.0,
                ..Hit::strike(Target::Building(0), 1.0, 1, Some(Id::from("shell")))
            });
            let from = w.time;
            run_until(&mut w, 20.0, |w| w.buildings[0].besieged.is_none());
            w.time - from
        };
        // Its own 7 seconds, or the bombarder's 1 and 10 to fire again.
        // Each looks once a second.
        assert!((7.0..=8.1).contains(&besieged(false)));
        assert!((11.0..=12.1).contains(&besieged(true)));
    }

    /// A bombardment hit on building 0 of `w` by the rifleman, on orders to
    /// bombard with a weapon that takes 10 seconds to fire again.
    fn shell_building(w: &mut World) {
        w.rules.supply_rules.bombard_timeout = 1.0;
        w.organizations[0].task.bombarding = true;
        w.land(Hit {
            from: Some(Target::Unit(0)),
            used: UseKind::Bombardment,
            recharge: 10.0,
            ..Hit::strike(Target::Building(0), 1.0, 1, Some(Id::from("shell")))
        });
    }

    #[test]
    fn a_building_remembers_its_bombarders_until_theyre_gone() {
        let mut w = siege(&[building(20, 2, [10.0, 40.0])]);
        shell_building(&mut w);
        let known = &w.buildings[0].bombarded;
        assert_eq!(known.len(), 1);
        assert_eq!(
            (known[0].by, known[0].length),
            (Piece::Organization(0), 11.0)
        );
        // Its other damage lapses first, but the bombarder is still held to.
        run(&mut w, 9.0);
        assert!(w.buildings[0].besieged.is_some());
        w.destroy(0);
        run(&mut w, 1.1);
        assert!(w.buildings[0].bombarded.is_empty());
        assert!(w.buildings[0].besieged.is_none());
    }

    #[test]
    fn only_a_bombardments_damage_is_remembered_against_a_building() {
        let remembered = |used, kind: Option<&str>| {
            let mut w = siege(&[building(20, 2, [10.0, 40.0])]);
            w.land(Hit {
                from: Some(Target::Unit(0)),
                used,
                ..Hit::strike(Target::Building(0), 0.0, 1, kind.map(Id::from))
            });
            (
                !w.buildings[0].bombarded.is_empty(),
                w.buildings[0].besieged.is_some(),
            )
        };
        // Even what its armour takes to nothing.
        assert_eq!(
            remembered(UseKind::Bombardment, Some("shell")),
            (true, true)
        );
        assert_eq!(remembered(UseKind::Bombardment, None), (false, false));
        assert_eq!(remembered(UseKind::Attack, Some("shell")), (false, false));
    }

    #[test]
    fn armed_enemies_come_before_buildings() {
        // The house is nearer, but the enemy soldier can fire back.
        let mut w = battle(
            &[1, 2],
            vec![
                soldier(vec![rifle(12.0, 30.0)]),
                soldier(vec![rifle(6.0, 1.0)]),
            ],
            at_war(),
        );
        w.add_buildings(&[building(20, 2, [16.0, 10.0])]);
        // It engages, then fires.
        w.tick();
        w.tick();
        assert_eq!(w.units[0].target, Some(Target::Unit(1)));
        assert_eq!(w.buildings[0].health, 100.0);
        run(&mut w, 10.0);
        assert!(!w.units[1].alive());
        assert_eq!(w.units[0].target, Some(Target::Building(0)));
    }

    /// Player 1's soldier at 10,10 with `weapon`, a friend of its at
    /// 10,21.5 and enemies at 10,20, 11,20, 10,22.5 and 10,26, close
    /// enough to fire on.
    fn volleyed(weapon: Weapon) -> World {
        let mut w = battle(
            &[1, 1, 2, 2, 2, 2],
            vec![
                soldier(vec![weapon]),
                soldier(Vec::new()),
                soldier(Vec::new()),
                soldier(Vec::new()),
                soldier(Vec::new()),
                soldier(Vec::new()),
            ],
            at_war(),
        );
        let at = [
            [10.0, 21.5],
            [10.0, 20.0],
            [11.0, 20.0],
            [10.0, 22.5],
            [10.0, 26.0],
        ];
        for (u, at) in at.into_iter().enumerate() {
            w.units[u + 1].position = at;
            w.units[u + 1].previous = at;
        }
        w
    }

    fn volley_gun() -> Weapon {
        Weapon {
            volley_area: 3.0,
            max_targets: 2,
            ..rifle(30.0, 40.0)
        }
    }

    fn healths(w: &World) -> Vec<f32> {
        w.units.iter().map(|u| u.health).collect()
    }

    #[test]
    fn a_volley_strikes_its_nearest_valid_targets_each_on_its_own() {
        let mut gun = volley_gun();
        gun.hits.push(hit("self", true, Does::Morale(0.5)));
        let mut w = volleyed(gun.clone());
        let mut fired = Fired::default();
        let aimed = ShotAt::Thing(Target::Unit(2));
        let applied = w.shoot(Target::Unit(0), 0, &gun, aimed, false, &mut fired);
        // The one aimed at and the nearest other enemy, at full strength,
        // and the user's own effect once.
        assert_eq!(applied, [Target::Unit(2), Target::Unit(3)]);
        let on_user = fired.hits.iter().filter(|h| h.on_user).count();
        assert_eq!(on_user, 1);
        w.land_all(fired.hits, &mut Vec::new());
        assert_eq!(healths(&w), [100.0, 100.0, 60.0, 60.0, 100.0, 100.0]);
        // With no limit, all within 3 of it: not the friend, nor the one
        // 6 off.
        let unlimited = Weapon {
            max_targets: 0,
            ..gun
        };
        let w = volleyed(unlimited.clone());
        let mut fired = Fired::default();
        let applied = w.shoot(Target::Unit(0), 0, &unlimited, aimed, false, &mut fired);
        assert_eq!(applied.len(), 3);
        assert!(!applied.contains(&Target::Unit(1)) && !applied.contains(&Target::Unit(5)));
    }

    #[test]
    fn a_volley_with_a_projectile_fires_one_at_each_target() {
        let gun = Weapon {
            flight: Some(data::Flight {
                kind: data::FlightKind::Straight,
                speed: 25.0,
                life: 0.0,
            }),
            ..volley_gun()
        };
        let mut w = volleyed(gun.clone());
        let mut fired = Fired::default();
        let aimed = ShotAt::Thing(Target::Unit(2));
        let applied = w.shoot(Target::Unit(0), 0, &gun, aimed, false, &mut fired);
        assert!(applied.is_empty());
        let targets: Vec<_> = fired.launched.iter().map(|p| p.target).collect();
        assert_eq!(targets, [Some(Target::Unit(2)), Some(Target::Unit(3))]);
        w.flying = fired.launched;
        // Fired just now, it doesn't fire again meanwhile.
        w.units[0].fired_ago[0] = 0.0;
        run(&mut w, 1.0);
        assert_eq!(healths(&w), [100.0, 100.0, 60.0, 60.0, 100.0, 100.0]);
    }

    #[test]
    fn a_volley_with_an_area_and_no_projectile_blasts_its_aim_once_a_target() {
        let gun = Weapon {
            area: 1.0,
            ..volley_gun()
        };
        let mut w = volleyed(gun.clone());
        let mut fired = Fired::default();
        let aimed = ShotAt::Thing(Target::Unit(2));
        w.shoot(Target::Unit(0), 0, &gun, aimed, false, &mut fired);
        w.land_all(fired.hits, &mut Vec::new());
        // Two blasts round 10,20, each catching both enemies there.
        assert_eq!(healths(&w), [100.0, 100.0, 20.0, 20.0, 100.0, 100.0]);
    }

    fn hit(targets: &str, on_user: bool, does: Does) -> WeaponHit {
        let targets = data::Targets {
            required: (targets.split(' ').filter(|t| !t.is_empty()).map(Id::from)).collect(),
            excluded: Vec::new(),
        };
        WeaponHit {
            targets,
            on_user,
            does,
        }
    }

    fn of(kind: &str, amount: f32) -> Damage {
        Damage {
            kind: Id::from(kind),
            amount,
        }
    }

    /// Player 1's soldier firing `weapon`, and player 2's, 10 off, it's
    /// aimed at, with what each hit of a use does to what, the user's
    /// first.
    fn used(weapon: Weapon, flags: &[&str]) -> (World, Vec<(Target, f32)>) {
        let mut target = soldier(Vec::new());
        target.flags = flags.iter().map(|&f| Id::from(f)).collect();
        let w = battle(
            &[1, 2],
            vec![soldier(vec![weapon.clone()]), target],
            at_war(),
        );
        let (s, t) = (Target::Unit(0), Target::Unit(1));
        let mut hits = Vec::new();
        w.use_on_user(&weapon, (s, 1), &mut hits);
        let at = w.impact(s, &weapon, w.position(t));
        w.strike(&weapon, at, Some(t), (s, 1), UseKind::Attack, &mut hits);
        let done = hits.iter().map(|h| (h.target, h.amount)).collect();
        (w, done)
    }

    fn sniper() -> Weapon {
        let mut weapon = rifle(12.0, 10.0);
        weapon.targets = Default::default();
        weapon
            .hits
            .push(hit("infantry", false, Does::Add(of("gunfire", 250.0))));
        weapon
    }

    #[test]
    fn each_effect_reaches_only_what_its_own_targets_match() {
        let (_, hits) = used(sniper(), &["infantry"]);
        assert_eq!(hits, [(Target::Unit(1), 10.0), (Target::Unit(1), 250.0)]);
        let (_, hits) = used(sniper(), &["tank"]);
        assert_eq!(hits, [(Target::Unit(1), 10.0)]);
    }

    #[test]
    fn a_things_last_hit_is_the_last_effect_to_reach_it() {
        let mut w = battle(
            &[1, 2],
            vec![soldier(vec![sniper()]), soldier(vec![])],
            at_war(),
        );
        w.rules.damage_filters.insert("gunfire".into(), 4);
        let mut hits = Vec::new();
        let (s, t) = (Target::Unit(0), Target::Unit(1));
        w.strike(
            &sniper(),
            w.position(t),
            Some(t),
            (s, 1),
            UseKind::Attack,
            &mut hits,
        );
        for hit in hits {
            w.land(hit);
        }
        let struck = w.units[1].struck.unwrap();
        assert_eq!((struck.filter, struck.damage), (4, 250.0));
    }

    #[test]
    fn effects_after_the_one_that_kills_still_land_before_the_death_counts() {
        let mut w = battle(
            &[1, 2],
            vec![soldier(vec![sniper()]), soldier(vec![])],
            at_war(),
        );
        w.rules.damage_filters.insert("gunfire".into(), 4);
        // Its death is picked by the gunfire, not the pierce that killed.
        let deaths = vec![
            data::Death {
                ids: "shot".into(),
                filter: 4,
                threshold: 100.0,
                weight: 1.0,
                length: 1.0,
            },
            data::Death {
                ids: "pierced".into(),
                filter: data::ANY_DAMAGE,
                threshold: 0.0,
                weight: 1.0,
                length: 1.0,
            },
        ];
        w.rules
            .animation_sets
            .insert("soldier".into(), plays(deaths));
        w.units[1].health = 5.0;
        let mut hits = Vec::new();
        let (s, t) = (Target::Unit(0), Target::Unit(1));
        w.strike(
            &sniper(),
            w.position(t),
            Some(t),
            (s, 1),
            UseKind::Attack,
            &mut hits,
        );
        w.land_all(hits, &mut Vec::new());
        assert!(!w.units[1].alive());
        assert_eq!(w.units[1].death, Some(Id::from("shot")));
    }

    #[test]
    fn each_hit_notes_the_health_it_took_in_order_past_what_was_left() {
        let mut w = battle(
            &[1, 2],
            vec![soldier(vec![sniper()]), soldier(vec![])],
            at_war(),
        );
        w.units[1].health = 5.0;
        let mut hits = Vec::new();
        let (s, t) = (Target::Unit(0), Target::Unit(1));
        w.strike(
            &sniper(),
            w.position(t),
            Some(t),
            (s, 1),
            UseKind::Attack,
            &mut hits,
        );
        w.land_all(hits, &mut Vec::new());
        let dealt: Vec<_> = (w.dealt().iter())
            .map(|d| (d.number, d.to, d.amount, d.by, d.what.clone()))
            .collect();
        let damage = |kind: &str, additive| crate::Dealing::Damage {
            kind: Some(Id::from(kind)),
            additive,
        };
        assert_eq!(
            dealt,
            [
                (1, t, 10.0, Some(s), damage("gunfire", false)),
                // The unit the first killed still takes the second.
                (2, t, 250.0, Some(s), damage("gunfire", true)),
            ]
        );
        assert!(w.dealt().iter().all(|d| d.time == w.time));
    }

    #[test]
    fn what_takes_no_health_notes_nothing() {
        let mut gun = rifle(12.0, 10.0);
        gun.hits = vec![hit("", false, Does::Morale(5.0))];
        let (mut w, hits) = used(gun.clone(), &["infantry"]);
        assert_eq!(hits, [(Target::Unit(1), 0.0)]);
        let mut hits = Vec::new();
        let (s, t) = (Target::Unit(0), Target::Unit(1));
        w.strike(
            &gun,
            w.position(t),
            Some(t),
            (s, 1),
            UseKind::Attack,
            &mut hits,
        );
        w.land_all(hits, &mut Vec::new());
        assert!(w.dealt().is_empty());
    }

    #[test]
    fn what_goes_to_the_user_lands_first_and_isnt_an_enemys() {
        let mut charge = rifle(1.0, 200.0);
        charge
            .hits
            .push(hit("self", true, Does::Add(of("explosive", 900.0))));
        let (mut w, hits) = used(charge.clone(), &["infantry"]);
        assert_eq!(hits, [(Target::Unit(0), 900.0), (Target::Unit(1), 200.0)]);
        // Resistance lessens it.
        let resists = &mut w.units[0].fighter_mut().resists;
        resists.insert("explosive".into(), 0.5);
        let mut hits = Vec::new();
        w.use_on_user(&charge, (Target::Unit(0), 1), &mut hits);
        assert_eq!(hits[0].amount, 450.0);
        let mut hits = Vec::new();
        w.use_on_user(&charge, (Target::Unit(0), 1), &mut hits);
        w.use_on_user(&charge, (Target::Unit(0), 1), &mut hits);
        for hit in hits {
            w.land(hit);
        }
        // It's dead, credited to no enemy, and never struck by one.
        assert!(!w.units[0].alive());
        assert!(w.units[0].struck.is_none() && w.units[0].besieged.is_none());
    }

    #[test]
    fn main_damage_only_for_the_user_spares_what_its_aimed_at() {
        let mut pole = rifle(5.0, 0.0);
        pole.hits = vec![hit("self", true, Does::Main(of("blast", 25.0)))];
        let (_, hits) = used(pole, &["infantry"]);
        assert_eq!(hits, [(Target::Unit(0), 25.0)]);
    }

    #[test]
    fn an_area_centred_on_its_user_hits_round_it_wherever_it_was_aimed() {
        let mut charge = rifle(12.0, 50.0);
        charge.area = 1.0;
        charge.centred_on_user = true;
        let (_, hits) = used(charge.clone(), &["infantry"]);
        assert!(hits.is_empty());
        let mut w = battle(
            &[1, 2, 2],
            vec![soldier(vec![]), soldier(vec![]), soldier(vec![])],
            at_war(),
        );
        w.units[2].position = [10.5, 10.0];
        let (s, t) = (Target::Unit(0), Target::Unit(1));
        let mut hits = Vec::new();
        let at = w.impact(s, &charge, w.position(t));
        w.strike(&charge, at, Some(t), (s, 1), UseKind::Attack, &mut hits);
        let hit: Vec<Target> = hits.iter().map(|h| h.target).collect();
        assert_eq!(hit, [Target::Unit(2)]);
    }

    #[test]
    fn a_ground_aimed_shot_centred_on_its_user_reaches_only_what_is_at_it() {
        let mut charge = rifle(12.0, 50.0);
        charge.target_location = true;
        charge.centred_on_user = true;
        let mut w = battle(&[1, 2], vec![soldier(vec![]), soldier(vec![])], at_war());
        let (s, t) = (Target::Unit(0), Target::Unit(1));
        let hit = |w: &World, charge: &Weapon| {
            let mut hits = Vec::new();
            let at = w.impact(s, charge, w.position(t));
            w.strike(charge, at, Some(t), (s, 1), UseKind::Attack, &mut hits);
            hits.len()
        };
        assert_eq!(hit(&w, &charge), 0);
        w.units[1].position = w.units[0].position;
        assert_eq!(hit(&w, &charge), 1);
        // Without an area or the ground to aim at, the flag does nothing.
        w.units[1].position = [30.0, 10.0];
        charge.target_location = false;
        assert_eq!(hit(&w, &charge), 1);
    }

    #[test]
    fn falloff_lessens_main_damage_and_morale_but_not_additive_damage() {
        let mut shell = rifle(12.0, 100.0);
        shell.targets = Default::default();
        (shell.area, shell.full_within, shell.edge_damage) = (4.0, 0.0, 0.5);
        shell
            .hits
            .push(hit("", false, Does::Add(of("explosive", 40.0))));
        shell.hits.push(hit("", false, Does::Morale(2.0)));
        let w = battle(&[1, 2], vec![soldier(vec![]), soldier(vec![])], at_war());
        let (s, t) = (Target::Unit(0), Target::Unit(1));
        let mut hits = Vec::new();
        let at = [w.position(t)[0] + 4.0, w.position(t)[1]];
        w.strike(&shell, at, Some(t), (s, 1), UseKind::Attack, &mut hits);
        let done: Vec<(f32, f32)> = hits.iter().map(|h| (h.amount, h.morale)).collect();
        assert_eq!(done, [(50.0, 0.0), (40.0, 0.0), (0.0, 1.0)]);
    }

    #[test]
    fn an_edge_factor_above_one_is_no_falloff() {
        let shell = Weapon {
            area: 6.0,
            full_within: 2.0,
            edge_damage: 1.5,
            ..rifle(30.0, 40.0)
        };
        assert_eq!(falloff(&shell, 4.0), 1.0);
        assert_eq!(falloff(&shell, 6.0), 1.0);
    }

    #[test]
    fn resistance_always_lets_a_twentieth_through() {
        let mut tank = soldier(Vec::new());
        tank.resists = [(Id::from("gunfire"), 0.98), (Id::from("explosive"), 1.2)].into();
        let main = damage(&of("gunfire", 100.0), &tank, &[], 1.0, Blow::default());
        assert!((main - 5.0).abs() < 1e-4);
        assert!((added(&of("explosive", 100.0), &tank, &[]) - 5.0).abs() < 1e-4);
    }

    #[test]
    fn a_property_held_more_than_one_way_resists_once() {
        let mut w = battle(
            &[1, 2],
            vec![soldier(Vec::new()), soldier(Vec::new())],
            at_war(),
        );
        let walls = CombatEffect {
            resists: vec![(Id::from("gunfire"), 0.4)],
            ..Default::default()
        };
        w.rules.combat_effects.insert("walls".into(), walls.clone());
        w.rules.combat_effects.insert("sandbags".into(), walls);
        // Its template's own copy is in its fighter already.
        w.rules.kinds.insert("soldier".into(), kind(&["walls"]));
        w.units[1].fighter_mut().resists = [(Id::from("gunfire"), 0.4)].into();
        let held = |property: &str| crate::Held {
            property: Id::from(property),
            until: f32::INFINITY,
            by: None,
        };
        w.units[1].properties.push(held("walls"));
        let hit = |w: &World| {
            let t = Target::Unit(1);
            let shelter = w.shelter(t);
            let ground = w.protection(t, &shelter);
            let f = w.fighter(t).unwrap();
            damage(&of("gunfire", 100.0), f, &ground, 1.0, Blow::default())
        };
        assert!((hit(&w) - 60.0).abs() < 1e-4);
        // Its regiment's copy too, and a different property adds up.
        w.organizations[1].properties.push(held("walls"));
        assert!((hit(&w) - 60.0).abs() < 1e-4);
        w.units[1].properties.push(held("sandbags"));
        assert!((hit(&w) - 20.0).abs() < 1e-4);
    }

    #[test]
    fn area_shots_pass_over_what_isnt_targetable() {
        let mut shell = rifle(12.0, 40.0);
        shell.targets = Default::default();
        shell.area = 4.0;
        let mut w = battle(
            &[1, 2, 2],
            vec![soldier(vec![]), soldier(vec![]), soldier(vec![])],
            at_war(),
        );
        w.units[2].position = [11.0, 20.0];
        w.units[2].fighter_mut().targetable = false;
        let (s, t) = (Target::Unit(0), Target::Unit(1));
        let mut hits = Vec::new();
        w.strike(
            &shell,
            w.position(t),
            Some(t),
            (s, 1),
            UseKind::Attack,
            &mut hits,
        );
        let hit: Vec<Target> = hits.iter().map(|h| h.target).collect();
        assert_eq!(hit, [Target::Unit(1)]);
    }

    #[test]
    fn a_property_given_the_user_reaches_it() {
        let mut charge = rifle(1.0, 20.0);
        let rush = Does::Give {
            property: Id::from("rush"),
            seconds: 5.0,
        };
        charge.hits.push(hit("self", true, rush));
        let (mut w, _) = used(charge.clone(), &["infantry"]);
        let mut hits = Vec::new();
        w.use_on_user(&charge, (Target::Unit(0), 1), &mut hits);
        w.land_all(hits, &mut Vec::new());
        let holds = |u: usize| {
            w.units[u]
                .properties
                .iter()
                .any(|h| h.property.as_str() == "rush")
        };
        assert!(holds(0) && !holds(1));
    }
}
