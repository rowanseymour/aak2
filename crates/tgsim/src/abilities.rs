//! Units choosing what to fight and which of their abilities to use on it.

use tgdata::{Does, Id, Ratings, Weapon};

use crate::astray::Errand;
use crate::combat::recharged;
use crate::combat::{ShotAt, resistance};
use crate::{CONTACT, Order, Target, UseOn, World, distance, next_chance};

/// How one of a unit's abilities rates against a target it can be used
/// on, worst first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Rating {
    /// Out of range, for a unit that can go after it.
    MoveIntoRange,
    /// In reach but not ready.
    Wait,
    UseNow,
}

impl Rating {
    fn of(self, amounts: &Ratings) -> f32 {
        match self {
            Rating::MoveIntoRange => amounts.move_into_range,
            Rating::Wait => amounts.wait,
            Rating::UseNow => amounts.use_now,
        }
    }
}

/// The ability a unit would use on a target, and how it scores there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Pick {
    /// By index into its fighter's weapons.
    pub weapon: usize,
    /// How far it reaches.
    pub range: f32,
    pub rating: Rating,
    pub score: f32,
}

/// What a unit standing alone does about the regiment it was ordered to
/// attack as a whole.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum AtRegiment {
    /// Goes after its position with this weapon, waits for it, or fires.
    Fire(Pick),
    /// Takes on this enemy that hit it instead, forgetting the regiment.
    DrawnOff(Target),
    /// Has no weapon for it any more, and gives it up.
    Over,
}

impl World {
    /// Whether the unit at `u` has `weapon` to use: it isn't one of its
    /// defender's, which fire on their own, it holds all the properties it
    /// needs, its regiment's level is within its limits, and it's a
    /// bombarding one while its organization bombards. A lone unit is
    /// never given a level, so no limit holds it back.
    pub(crate) fn has(&self, u: usize, weapon: &Weapon) -> bool {
        let r = self.units[u].organization;
        let organization = &self.organizations[r];
        let [lowest, highest] = weapon.choice.levels;
        let level = organization.level;
        let levelled = !self.lone(r);
        !weapon.defends
            && (weapon.bombard || !organization.task.bombarding)
            && (!levelled || lowest.is_none_or(|l| level >= l))
            && (!levelled || highest.is_none_or(|h| level <= h))
            && weapon.choice.requires.iter().all(|p| self.unit_holds(u, p))
    }

    /// Whether building `b` holds property `p`: from its template, its
    /// side's technologies or what it, or the regiment it stands as, holds
    /// for a time.
    pub(crate) fn building_holds(&self, b: usize, p: &Id) -> bool {
        let building = &self.buildings[b];
        let kind = self.rules.kinds.get(&building.template);
        let on = self.weighed(crate::Target::Building(b));
        (kind.is_some_and(|k| k.properties.contains(p)) && self.keeps_own(&on, p))
            || (self.holds(building.owner, p) && self.keeps_side_copy(building.owner, &on, p))
            || (self.stood_as(b)).is_some_and(|r| self.handed_down(r).any(|h| &h.property == p))
            || building.properties.iter().any(|h| &h.property == p)
    }

    /// Whether the unit at `u` holds property `p`: from its template, its
    /// side's technologies, its organization's level, its own as a hero,
    /// its stance, its organization's entrenchment or what it or its
    /// organization holds for a time.
    pub(crate) fn unit_holds(&self, u: usize, p: &Id) -> bool {
        let unit = &self.units[u];
        let r = unit.organization;
        let organization = &self.organizations[r];
        let kind = self.rules.kinds.get(&unit.template);
        let on = self.weighed(crate::Target::Unit(u));
        (kind.is_some_and(|k| k.properties.contains(p)) && self.keeps_own(&on, p))
            || (self.holds(organization.owner, p)
                && self.keeps_side_copy(organization.owner, &on, p))
            || self.level_property(r) == Some(p)
            || self.hero_level_property(u) == Some(p)
            || self.stance_property(u) == Some(p)
            || self.entrenched_on(u).any(|e| e == p)
            || self.handed_down(r).any(|h| &h.property == p)
            || unit.properties.iter().any(|h| &h.property == p)
    }

    /// How far each of the unit at `u`'s weapons reaches: its own range,
    /// and what its properties add to those that fire projectiles or
    /// bombard.
    pub(crate) fn ranges(&self, u: usize) -> Vec<f32> {
        let Some(fighter) = &self.units[u].fighter else {
            return Vec::new();
        };
        let boost = self.boost(u);
        (fighter.weapons.iter())
            .map(|w| {
                let projectile = w.projectile.is_some() || w.flight.is_some();
                crate::value::boosted_range(w.range, projectile, w.bombard, &boost)
            })
            .collect()
    }

    /// Whether the unit at `u`'s weapon `w` has recharged.
    pub(crate) fn ready(&self, u: usize, w: usize) -> bool {
        let unit = &self.units[u];
        let (Some(fighter), Some(&ago)) = (&unit.fighter, unit.fired_ago.get(w)) else {
            return false;
        };
        ago.is_infinite()
            || recharged(
                ago,
                self.fire_rate(Target::Unit(u)),
                fighter.weapons[w].recharge,
            )
    }

    /// Game seconds from now the unit at `u`'s weapon `w` will have
    /// recharged by, from a step to `most`, as [`World::ready`] will find it.
    pub(crate) fn recharged_in(&self, u: usize, w: usize, most: f32) -> f32 {
        let unit = &self.units[u];
        let (Some(fighter), Some(&ago)) = (&unit.fighter, unit.fired_ago.get(w)) else {
            return most;
        };
        let (rate, recharge) = (self.fire_rate(Target::Unit(u)), fighter.weapons[w].recharge);
        let left = recharge / rate - ago;
        if left < most {
            left.max(self.step())
        } else {
            most
        }
    }

    /// Whether the unit at `u` can go after what's out of its range: it
    /// moves, and its organization's engaged or it's been ordered alone to
    /// fight.
    fn can_close(&self, u: usize) -> bool {
        let unit = &self.units[u];
        let r = unit.organization;
        let alone = matches!(unit.errand, Some(Errand::Attack(_) | Errand::Fight)) || self.lone(r);
        unit.speed_max > 0.0 && (alone || !self.organizations[r].engaged.is_empty())
    }

    /// Whether the unit at `u` could use `weapon` on `t`, however far it
    /// is: `t` matches its targets, is beyond its minimum range and is
    /// within its turret's arc.
    pub(crate) fn bears_on(&self, u: usize, weapon: &Weapon, t: Target) -> bool {
        self.could_aim(Target::Unit(u), weapon, t)
    }

    /// [`World::bears_on`] for any `s`, a building included.
    pub(crate) fn could_aim(&self, s: Target, weapon: &Weapon, t: Target) -> bool {
        // Most weapons have no minimum range, and spare working out the gap.
        let inside = || self.gap(s, t).is_some_and(|g| weapon.too_near(g));
        self.can_target(s, weapon, t)
            && !(weapon.min_range > 0.0 && inside())
            && self.in_arc(s, weapon, t)
    }

    /// How the unit at `u`'s weapon `w`, reaching `range`, rates against
    /// `t`, if it can be used on it at all.
    pub(crate) fn rate(&self, u: usize, w: usize, range: f32, t: Target) -> Option<Rating> {
        let weapon = self.units[u].fighter.as_ref()?.weapons.get(w)?;
        if self.fighter(t).is_none() || !self.bears_on(u, weapon, t) {
            return None;
        }
        if self.gap(Target::Unit(u), t).is_some_and(|g| g > range) {
            return self.can_close(u).then_some(Rating::MoveIntoRange);
        }
        Some(match self.ready(u, w) {
            true if self.nothing_to_give(weapon, t) || self.mate_enchanting(u, weapon, t) => {
                Rating::Wait
            }
            true => Rating::UseNow,
            false => Rating::Wait,
        })
    }

    /// Whether `t` would refuse `weapon` as an enchanting ability: it
    /// already holds one of the properties it gives.
    pub(crate) fn nothing_to_give(&self, weapon: &Weapon, t: Target) -> bool {
        let holds = |p: &Id| match t {
            Target::Unit(v) => self.unit_holds(v, p),
            Target::Building(b) => self.building_holds(b, p),
        };
        weapon.enchanting
            && (weapon.hits.iter())
                .any(|h| matches!(&h.does, Does::Give { property, .. } if holds(property)))
    }

    /// Whether another unit of the unit at `u`'s regiment is in the middle
    /// of using the enchanting ability `weapon` on `t`: turning to it, or
    /// with its shot gone off and the use not yet over.
    fn mate_enchanting(&self, u: usize, weapon: &Weapon, t: Target) -> bool {
        let unit = &self.units[u];
        let r = unit.organization;
        // The same ability: by its definition, or for one with none, the
        // same weapon of the same template.
        let mine = (unit.fighter.as_ref()).and_then(|f| f.weapons.iter().position(|w| w == weapon));
        let same = |v: usize, w: usize| {
            let theirs = (self.units[v].fighter.as_ref()).and_then(|f| f.weapons.get(w));
            theirs.is_some_and(|theirs| match &weapon.definition {
                Some(d) => theirs.definition.as_ref() == Some(d),
                None => self.units[v].template == unit.template && mine == Some(w),
            })
        };
        let on_it = |v: usize| {
            let mate = &self.units[v];
            let turning = (mate.using.as_ref())
                .is_some_and(|using| using.target == UseOn::Thing(t) && same(v, using.weapon));
            let shooting = self.time < mate.used_till
                && mate.shot_at == Some(ShotAt::Thing(t))
                && mate.shot.is_some_and(|(_, w)| same(v, w));
            turning || shooting
        };
        weapon.enchanting && (self.organizations[r].units.iter()).any(|&v| v != u && on_it(v))
    }

    /// What the unit at `u`'s weapon `w`, rating `rating` against `t`,
    /// scores. Going after a target with a weapon still recharging scores
    /// as waiting would, but with its fighter's bonus for moving.
    pub(crate) fn score(&self, u: usize, w: usize, rating: Rating, t: Target) -> f32 {
        self.score_at(u, w, rating, Some(t))
    }

    /// What the unit at `u`'s weapon `w`, rating `rating`, scores against
    /// `t`, or used on the ground for none.
    pub(crate) fn score_at(&self, u: usize, w: usize, rating: Rating, t: Option<Target>) -> f32 {
        let Some(fighter) = &self.units[u].fighter else {
            return 0.0;
        };
        let weapon = &fighter.weapons[w];
        let choice = &weapon.choice;
        let as_if = match rating == Rating::MoveIntoRange && !self.ready(u, w) {
            true => Rating::Wait,
            false => rating,
        };
        let own = choice.priority * as_if.of(&choice.weight) + as_if.of(&choice.bonus);
        let score = own + rating.of(&fighter.bonus);
        let main = weapon.main_damage().next();
        match (
            fighter.check_resistance,
            main,
            t.and_then(|t| Some((t, self.fighter(t)?))),
        ) {
            (true, Some(d), Some((t, target))) => {
                let shelter = self.shelter(t);
                let ground = self.protection(t, &shelter);
                score * resistance(target, &ground, &d.kind)
            }
            _ => score,
        }
    }

    /// The best of the unit at `u`'s weapons, reaching `ranges`, to use on
    /// `t`, if any can be. Ties go, in the weapons' order, to the longer
    /// range of those to go after it with, else to the higher priority,
    /// the shorter range, then a coin from `rng`.
    pub(crate) fn choose(
        &self,
        u: usize,
        ranges: &[f32],
        t: Target,
        rng: &mut u32,
    ) -> Option<Pick> {
        let rate = |w: usize, range: f32| self.rate(u, w, range, t);
        self.choose_by(
            u,
            ranges,
            rate,
            |w, rating| self.score(u, w, rating, t),
            rng,
        )
    }

    /// As [`World::choose`], each weapon by index, reaching the range it's
    /// given, rated by `rate` and scored by `score`.
    fn choose_by(
        &self,
        u: usize,
        ranges: &[f32],
        rate: impl Fn(usize, f32) -> Option<Rating>,
        score: impl Fn(usize, Rating) -> f32,
        rng: &mut u32,
    ) -> Option<Pick> {
        use std::cmp::Ordering::{Equal, Greater, Less};
        let fighter = self.units[u].fighter.as_ref()?;
        let mut best: Option<Pick> = None;
        for (w, weapon) in fighter.weapons.iter().enumerate() {
            if !self.has(u, weapon) {
                continue;
            }
            let range = ranges[w];
            let Some(rating) = rate(w, range) else {
                continue;
            };
            let pick = Pick {
                weapon: w,
                range,
                rating,
                score: score(w, rating),
            };
            let Some(was) = best else {
                best = Some(pick);
                continue;
            };
            let (old, old_range) = (&fighter.weapons[was.weapon].choice, ranges[was.weapon]);
            let better = match pick.score.total_cmp(&was.score) {
                Greater => true,
                Less => false,
                Equal if rating == Rating::MoveIntoRange => range > old_range,
                Equal => match weapon.choice.priority.total_cmp(&old.priority) {
                    Equal => match range.total_cmp(&old_range) {
                        Equal => next_chance(rng) < 0.5,
                        shorter => shorter.is_lt(),
                    },
                    higher => higher.is_gt(),
                },
            };
            if better {
                best = Some(pick);
            }
        }
        best
    }

    /// The most the unit at `u`'s weapon `w` can score, however it rates,
    /// before any resistance comes into it.
    fn best_score(&self, u: usize, w: usize) -> f32 {
        let Some(fighter) = &self.units[u].fighter else {
            return 0.0;
        };
        let choice = &fighter.weapons[w].choice;
        [Rating::MoveIntoRange, Rating::UseNow, Rating::Wait]
            .into_iter()
            .map(|r| {
                choice.priority * r.of(&choice.weight) + r.of(&choice.bonus) + r.of(&fighter.bonus)
            })
            .fold(f32::NEG_INFINITY, f32::max)
    }

    /// Whether any of the unit at `u`'s weapons it has but `w` can score
    /// more than `score`.
    fn bettered(&self, u: usize, w: usize, score: f32) -> bool {
        let Some(fighter) = &self.units[u].fighter else {
            return false;
        };
        (fighter.weapons.iter().enumerate())
            .any(|(v, weapon)| v != w && self.has(u, weapon) && self.best_score(u, v) > score)
    }

    /// Whether the unit at `u`, having started its weapon `w` on `t`, picks
    /// its target afresh at its next decision: waiting with `w` on `t`
    /// would score less than another of its weapons can.
    pub(crate) fn afresh_after_use(&self, u: usize, w: usize, t: Target) -> bool {
        self.bettered(u, w, self.score(u, w, Rating::Wait, t))
    }

    /// Whether the unit at `u`, waiting on its weapon `w`, picks its target
    /// afresh at its next decision: another of its weapons can score more
    /// than `w` can.
    pub(crate) fn afresh_after_wait(&self, u: usize, w: usize) -> bool {
        self.bettered(u, w, self.best_score(u, w))
    }

    /// What `t` adds to its best weapon's score for the unit at `u`: more
    /// while it's attacking that unit or another of its regiment.
    fn attacker_bonus(&self, u: usize, t: Target) -> f32 {
        let target = match t {
            Target::Unit(v) => self.units[v].target,
            Target::Building(b) => self.buildings[b].target,
        };
        let r = self.units[u].organization;
        match target {
            Some(Target::Unit(v)) if self.units[v].organization == r => self.rules.attacker_bonus,
            _ => 0.0,
        }
    }

    /// How far before others the unit at `u` takes on `t`: its
    /// organization's attack target, then armed enemies that are
    /// aggressive, then other armed ones, then what can be captured or
    /// destroyed, then the rest.
    fn tier(&self, u: usize, t: Target) -> u8 {
        self.tier_from(self.units[u].organization, t)
    }

    /// The tier of `enemy` as the organization at `r` sees it: an
    /// organization's is its highest member's.
    pub(crate) fn piece_tier(&self, r: usize, enemy: crate::Piece) -> u8 {
        match enemy {
            crate::Piece::Organization(e) => (self.survivors(e))
                .map(|v| self.tier_from(r, Target::Unit(v)))
                .max()
                .unwrap_or(0),
            crate::Piece::Building(b) => self.tier_from(r, Target::Building(b)),
        }
    }

    /// [`World::tier`] for the units of the organization at `r`, which
    /// is the same for each of them.
    fn tier_from(&self, r: usize, t: Target) -> u8 {
        let Some(f) = self.fighter(t) else {
            return 0;
        };
        let attacked = match (self.organizations[r].order, t) {
            (Order::Pursue(e), t) => self.piece(t) == e,
            _ => false,
        };
        let armed = !f.weapons.is_empty();
        let aggressive = match t {
            Target::Unit(v) => self.alone(v) || self.aggressive(self.units[v].organization),
            Target::Building(_) => false,
        };
        match (attacked, armed) {
            (true, _) if self.rules.attack_target_first => 6,
            (true, true) => 5,
            (false, true) if aggressive => 5,
            (true, false) => 4,
            (false, true) => 3,
            (false, false) if self.can_be_taken(t) || !self.has_body(t.into()) => 2,
            (false, false) => 1,
        }
    }

    /// Whether the unit at `u` stands in no regiment: a map places such a
    /// unit in an organization of its own template.
    pub(crate) fn alone(&self, u: usize) -> bool {
        let unit = &self.units[u];
        unit.template == self.organizations[unit.organization].template
    }

    /// Has the organization at `r` list what's
    /// [near enough](World::within_operational) for its members to take
    /// on afresh once its list is [`candidates_kept`](crate::Rules::candidates_kept)
    /// old, or keep none while it's moving, its members looking round it
    /// each time instead.
    pub(crate) fn list_candidates(&mut self, r: usize) {
        if self.position_moving(r) {
            self.organizations[r].candidates = None;
            return;
        }
        let organization = &self.organizations[r];
        let kept = self.rules.candidates_kept;
        if (organization.candidates)
            .as_ref()
            .is_some_and(|&(at, _)| self.time < at + kept)
        {
            return;
        }
        let near = self.targets().filter(|&t| self.within_operational(r, t));
        self.organizations[r].candidates = Some((self.time, near.collect()));
    }

    /// Whether the organization at `r`'s own position is moving: along a
    /// route, or still sliding after its leader.
    fn position_moving(&self, r: usize) -> bool {
        let organization = &self.organizations[r];
        let banner = &organization.banner;
        organization.route_end.is_some() || banner.at != banner.aim
    }

    /// Whether `t` is near enough the organization at `r` for its units to
    /// take on: its soft shape's circle reaches within the organization's
    /// operational range of the organization's own position, so a member
    /// chasing far out doesn't take the circle with it.
    pub(crate) fn within_operational(&self, r: usize, t: Target) -> bool {
        let organization = &self.organizations[r];
        let soft = self
            .fighter(t)
            .map_or(0.0, |f| crate::bounding_radius(f.soft));
        let reach = organization.operational_range.max(CONTACT);
        distance(organization.banner.at, self.position(t)) - soft <= reach
    }

    /// Whether `t` is among what the organization at `r` is engaged with,
    /// itself or by its organization.
    pub(crate) fn engaged_with(&self, r: usize, t: Target) -> bool {
        self.organizations[r].engaged.contains(&self.piece(t))
    }

    /// What the unit at `u` takes on, and with which weapon. It keeps its
    /// target while its organization's still engaged with it and it has a
    /// weapon for it, unless it's going after one below the aggressive,
    /// it's just used or waited on a weapon that isn't its best, or an
    /// enemy that's hit it, or that it's run into nearer than its target,
    /// since it last decided rates better; otherwise it picks afresh from
    /// the enemies [within its organization's operational range](World::within_operational),
    /// as its organization [last listed them](World::list_candidates)
    /// while it stands.
    /// A unit only picks while its organization is engaged and has handed
    /// it a target since it joined the fight, or it's been ordered alone to fight; one
    /// standing alone outside any regiment takes on what
    /// [`decide_lone`](World::decide_lone) has it; one
    /// ordered alone after a thing takes on only that, and one bombarding
    /// or going back to its regiment takes on nothing.
    pub(crate) fn decide_attack(&self, u: usize, rng: &mut u32) -> Option<(Target, Pick)> {
        let unit = &self.units[u];
        let r = unit.organization;
        let fighting = match unit.errand {
            Some(Errand::Attack(t)) => return self.decide_alone(u, t, rng),
            Some(Errand::Bombard(_) | Errand::Rejoin) => return None,
            Some(Errand::Fight) => true,
            None => false,
        };
        if self.lone(r) {
            return self.decide_lone(u, rng);
        }
        if self.organizations[r].engaged.is_empty() && !fighting {
            return None;
        }
        // One that's joined the fight since its regiment last handed out
        // targets, such as a man just landed, waits for the next.
        if !fighting && unit.handed.is_none() {
            return None;
        }
        let ranges = self.ranges(u);
        let near = |t: Target| self.within_operational(r, t) && !self.of_city(t);
        // What it's found no way to is left out, its own target and the
        // one it was handed included ([combat#unreachable-left-out]).
        //
        // [combat#unreachable-left-out]: ../../../docs/spec/combat.toml
        let reachable = |t: Target| !self.out_of_reach(u, t);
        let kept = unit
            .target
            .filter(|&t| self.engaged_with(r, t) && reachable(t))
            .and_then(|t| Some((t, self.choose(u, &ranges, t, rng)?)));
        let keeps = kept
            .filter(|&(t, _)| unit.closing.is_none() || self.tier(u, t) >= 5)
            .filter(|_| !unit.afresh);
        if let Some((t, pick)) = keeps {
            let by = self.struck_by(u);
            let off = |a: Target| distance(unit.position, self.position(a));
            let met = unit.met.filter(|&a| off(a) < off(t));
            let worth = |(a, p): (Target, Pick)| (p.rating, p.score + self.attacker_bonus(u, a));
            let mut best = (t, pick);
            for a in [by, met].into_iter().flatten() {
                if a == t || !near(a) || !reachable(a) {
                    continue;
                }
                if let Some(p) = self.choose(u, &ranges, a, rng)
                    && worth((a, p)) > worth(best)
                {
                    best = (a, p);
                }
            }
            return Some(best);
        }
        let from = unit.position;
        let listed =
            (self.organizations[r].candidates.as_ref()).filter(|_| !self.position_moving(r));
        let candidates: Vec<Target> = match listed {
            Some((_, list)) => (list.iter().copied())
                .filter(|&t| self.fighter(t).is_some() && !self.of_city(t))
                .collect(),
            None => self.targets().filter(|&t| near(t)).collect(),
        };
        let targetable = |t: Target| self.fighter(t).is_some_and(|f| f.targetable);
        let candidates =
            (candidates.into_iter()).filter(|&t| targetable(t) && self.hostile(r, self.piece(t)));
        // The lowest tier is only ever kept, never taken up afresh.
        let current = |t: Target| {
            unit.target == Some(t) || unit.handed == Some(self.piece(t)) && self.engaged_with(r, t)
        };
        let mut best: Option<(Target, Pick, (u8, f32, f32))> = None;
        for t in candidates.filter(|&t| reachable(t)) {
            let tier = self.tier(u, t);
            if tier < 2 && !current(t) {
                continue;
            }
            let pick = match kept {
                Some((k, pick)) if k == t => Some(pick),
                _ => self.choose(u, &ranges, t, rng),
            };
            let Some(pick) = pick else {
                continue;
            };
            let rank = (
                tier,
                pick.score + self.attacker_bonus(u, t),
                -distance(from, self.position(t)),
            );
            if best.as_ref().is_none_or(|(_, _, was)| rank > *was) {
                best = Some((t, pick, rank));
            }
        }
        best.map(|(t, pick, _)| (t, pick))
    }

    /// What the unit at `u`, standing alone outside any regiment, takes on:
    /// only a target it's given, one at a time. That's what it's fighting
    /// while it still has a weapon for it, else what it was ordered to
    /// attack; and with neither, an enemy that's hit it, unless it can't
    /// go after it or it's walking under any order. An enemy that hits
    /// it while it fights draws it off if it rates better. Walking, it
    /// fights nothing.
    fn decide_lone(&self, u: usize, rng: &mut u32) -> Option<(Target, Pick)> {
        let unit = &self.units[u];
        let r = unit.organization;
        if unit.moving() && unit.closing.is_none() {
            return None;
        }
        let ranges = self.ranges(u);
        let enemy = |t: Target| self.fighter(t).is_some() && self.hostile(r, self.piece(t));
        let mut pick = |t: Target| Some((t, self.choose(u, &ranges, t, rng)?));
        let ordered = match self.organizations[r].order {
            Order::Pursue(e) => Some(e),
            _ => None,
        };
        let fighting = (unit.target.filter(|&t| enemy(t)).and_then(&mut pick))
            .or_else(|| self.ordered_target(u, ordered?, &mut pick));
        let by = self.struck_by(u).filter(|&a| enemy(a));
        let Some(fighting) = fighting else {
            return (unit.speed_max > 0.0).then(|| pick(by?)).flatten();
        };
        let worth = |(a, p): (Target, Pick)| (p.rating, p.score + self.attacker_bonus(u, a));
        let drawn = (by.filter(|&a| a != fighting.0 && self.within_operational(r, a)))
            .and_then(&mut pick)
            .filter(|&a| worth(a) > worth(fighting));
        Some(drawn.unwrap_or(fighting))
    }

    /// Whether `t` is what the organization at `r` was ordered to attack:
    /// the one unit it was sent after, or any part of the enemy, but for a
    /// regiment a unit standing alone was ordered to attack as a whole.
    pub(crate) fn ordered_to_attack(&self, r: usize, t: Target) -> bool {
        let organization = &self.organizations[r];
        match (organization.order, organization.task.quarry) {
            (Order::Pursue(_), Some(q)) => t == Target::Unit(q),
            (Order::Pursue(_), None) if self.ordered_regiment(r).is_some() => false,
            (Order::Pursue(e), None) => self.piece(t) == e,
            _ => false,
        }
    }

    /// The regiment the organization at `r`, a unit standing alone, was
    /// ordered to attack as a whole, which is then its target itself
    /// rather than any of its members. A unit standing alone named by its
    /// organization is named itself.
    pub(crate) fn ordered_regiment(&self, r: usize) -> Option<usize> {
        let organization = &self.organizations[r];
        match (organization.order, organization.task.quarry) {
            (Order::Pursue(crate::Piece::Organization(e)), None)
                if self.lone(r) && !self.lone(e) =>
            {
                Some(e)
            }
            _ => None,
        }
    }

    /// Whether the unit at `u` could fire `weapon` at the regiment `e`'s
    /// position, however far it is: the regiment itself matches its
    /// targets, the spot is beyond its minimum range and within its
    /// turret's arc.
    pub(crate) fn bears_on_regiment(&self, u: usize, weapon: &Weapon, e: usize) -> bool {
        let s = Target::Unit(u);
        let at = self.organizations[e].banner.at;
        let inside = || self.gap_to_spot(s, at).is_some_and(|g| weapon.too_near(g));
        let regiment = crate::targets::Thing::Organization(e);
        self.reaches(self.user(s), &weapon.targets, regiment)
            && !(weapon.min_range > 0.0 && inside())
            && self.in_arc_at(s, weapon, at)
    }

    /// What the unit at `u`, standing alone and ordered to attack the
    /// regiment `e` as a whole, does about it: fires at the regiment's
    /// position with the weapon picked, unless an enemy that's hit it
    /// rates better and draws it off; or, with no weapon for the
    /// regiment any more, gives it up.
    pub(crate) fn decide_regiment(&self, u: usize, e: usize, rng: &mut u32) -> AtRegiment {
        let unit = &self.units[u];
        let r = unit.organization;
        let ranges = self.ranges(u);
        let at = self.organizations[e].banner.at;
        let rate = |w: usize, range: f32| {
            let weapon = unit.fighter.as_ref()?.weapons.get(w)?;
            if !self.bears_on_regiment(u, weapon, e) {
                return None;
            }
            if (self.gap_to_spot(Target::Unit(u), at)).is_some_and(|g| g > range) {
                return self.can_close(u).then_some(Rating::MoveIntoRange);
            }
            Some(match self.ready(u, w) {
                true => Rating::UseNow,
                false => Rating::Wait,
            })
        };
        let score = |w: usize, rating: Rating| self.score_at(u, w, rating, None);
        let Some(pick) = self.choose_by(u, &ranges, rate, score, rng) else {
            return AtRegiment::Over;
        };
        let enemy = |t: Target| self.fighter(t).is_some() && self.hostile(r, self.piece(t));
        let by = (self.struck_by(u)).filter(|&a| enemy(a) && self.within_operational(r, a));
        let drawn = by
            .and_then(|a| Some((a, self.choose(u, &ranges, a, rng)?)))
            .filter(|&(a, p)| {
                (p.rating, p.score + self.attacker_bonus(u, a)) > (pick.rating, pick.score)
            });
        match drawn {
            Some((a, _)) => AtRegiment::DrawnOff(a),
            None => AtRegiment::Fire(pick),
        }
    }

    /// What of `enemy`, which it was ordered to attack, the unit at `u`
    /// standing alone takes as its target with the weapon `pick` finds:
    /// the one unit it was sent after, the unit standing alone named by
    /// its organization, or the building. A whole regiment is no thing
    /// to take: it's [fought as itself](World::decide_regiment).
    fn ordered_target(
        &self,
        u: usize,
        enemy: crate::Piece,
        pick: &mut impl FnMut(Target) -> Option<(Target, Pick)>,
    ) -> Option<(Target, Pick)> {
        let from = self.units[u].position;
        let quarry = self.organizations[self.units[u].organization].task.quarry;
        let targets: Vec<Target> = match (enemy, quarry) {
            (crate::Piece::Building(b), _) => vec![Target::Building(b)],
            (_, Some(q)) => vec![Target::Unit(q)],
            (crate::Piece::Organization(e), None) if self.lone(e) => {
                self.survivors(e).map(Target::Unit).collect()
            }
            (crate::Piece::Organization(_), None) => Vec::new(),
        };
        let off = |t: &(Target, Pick)| distance(from, self.position(t.0));
        (targets.into_iter().filter_map(pick)).min_by(|a, b| off(a).total_cmp(&off(b)))
    }

    /// What's hit the unit at `u` since it last chose its target, for it
    /// to turn on: none while a trigger has it locked.
    fn struck_by(&self, u: usize) -> Option<Target> {
        let unit = &self.units[u];
        if self.locked(unit.id) {
            return None;
        }
        // Only an attack's hit has it turn on what made it.
        let fresh =
            |s: &crate::Struck| s.at >= unit.decided && s.used == crate::combat::UseKind::Attack;
        unit.struck.filter(fresh)?.from
    }

    /// What the unit at `u`, ordered alone after `t`, takes on: `t`,
    /// unless an enemy that's hit it from within its regiment's
    /// operational range, or that it's run into nearer than `t`, rates
    /// better.
    fn decide_alone(&self, u: usize, t: Target, rng: &mut u32) -> Option<(Target, Pick)> {
        let unit = &self.units[u];
        let r = unit.organization;
        let ranges = self.ranges(u);
        let pick = self.choose(u, &ranges, t, rng)?;
        let off = |a: Target| distance(unit.position, self.position(a));
        let by = (self.struck_by(u)).filter(|&a| self.within_operational(r, a));
        let met = unit.met.filter(|&a| off(a) < off(t));
        let worth = |(a, p): (Target, Pick)| (p.rating, p.score + self.attacker_bonus(u, a));
        let mut best = (t, pick);
        for a in [by, met].into_iter().flatten() {
            if a == t || !self.hostile(r, self.piece(a)) {
                continue;
            }
            if let Some(p) = self.choose(u, &ranges, a, rng)
                && worth((a, p)) > worth(best)
            {
                best = (a, p);
            }
        }
        Some(best)
    }
}

#[cfg(test)]
mod tests {
    use tgdata::{Choice, Id, Ratings, Weapon};

    use crate::testing::*;
    use crate::{Piece, Target};

    use super::Rating;

    fn choice(priority: f32, weight: [f32; 3], bonus: [f32; 3]) -> Choice {
        let ratings = |[move_into_range, use_now, wait]: [f32; 3]| Ratings {
            move_into_range,
            use_now,
            wait,
        };
        Choice {
            priority,
            weight: ratings(weight),
            bonus: ratings(bonus),
            ..Choice::default()
        }
    }

    /// The banzai infantryman of the combat spec's worked example: a rifle,
    /// and a charge only at vehicles that does far more.
    fn banzai() -> tgdata::Fighter {
        let gun = Weapon {
            recharge: 3.0,
            choice: choice(1.0, [1.0, 1.0, 0.0], [3.0, 50.0, 50.0]),
            ..rifle(12.0, 10.0)
        };
        let mut charge = Weapon {
            recharge: 50.0,
            targets: tgdata::Targets {
                required: vec![Id::from("enemy"), Id::from("vehicle")],
                excluded: Vec::new(),
            },
            hits: vec![tgdata::WeaponHit::main(tgdata::Damage {
                kind: Id::from("armor_piercing"),
                amount: 200.0,
            })],
            choice: choice(1.0, [1.0, 1.0, 0.0], [110.0, 110.0, 100.0]),
            ..rifle(0.5, 0.0)
        };
        charge.choice.lasts = 1.0;
        let mut man = soldier(vec![gun, charge]);
        man.check_resistance = true;
        man
    }

    fn tank() -> tgdata::Fighter {
        let mut tank = soldier(Vec::new());
        tank.health = 1000.0;
        tank.flags = vec![Id::from("vehicle")];
        tank.resists = [(Id::from("gunfire"), 0.6)].into();
        tank
    }

    #[test]
    fn units_run_at_what_their_best_ability_is_for_and_use_it() {
        let mut w = battle(&[1, 2], vec![banzai(), tank()], at_war());
        w.organizations[1].formations[0].aggressive = false;
        engage(&mut w, 0, vec![Piece::Organization(1)]);
        // The rifle could fire now, 1 × 1 + 50 at 0.4 for the tank's
        // resistance, but the charge scores 1 × 1 + 110 to go after it.
        let tank = Target::Unit(1);
        let rifle = w.rate(0, 0, 12.0, tank).unwrap();
        assert_eq!(rifle, Rating::UseNow);
        assert!((w.score(0, 0, rifle, tank) - 20.4).abs() < 1e-4);
        let best = w.choose(0, &w.ranges(0), tank, &mut 0).unwrap();
        assert_eq!(
            (best.weapon, best.rating, best.score),
            (1, Rating::MoveIntoRange, 111.0)
        );
        run(&mut w, 6.0);
        // It ran at the tank and charged it, never firing the rifle.
        assert_eq!(w.units[1].health, 800.0);
        assert!(w.gap(Target::Unit(0), tank).unwrap() <= 0.5);
        // Recharging, the charge now scores only as waiting would, 1 × 0 +
        // 100, but still beats the rifle's 20.4.
        let best = w.choose(0, &w.ranges(0), tank, &mut 0).unwrap();
        assert_eq!(
            (best.weapon, best.rating, best.score),
            (1, Rating::Wait, 100.0)
        );
    }

    #[test]
    fn units_use_their_rifle_on_what_their_charge_cant_reach() {
        let mut w = battle(&[1, 2], vec![banzai(), soldier(Vec::new())], at_war());
        engage(&mut w, 0, vec![Piece::Organization(1)]);
        let man = Target::Unit(1);
        let best = w.choose(0, &w.ranges(0), man, &mut 0).unwrap();
        assert_eq!(
            (best.weapon, best.rating, best.score),
            (0, Rating::UseNow, 51.0)
        );
        w.tick();
        assert_eq!(w.units[0].shot.map(|(_, w)| w), Some(0));
        // Recharging it waits, 1 × 0 + 50.
        let best = w.choose(0, &w.ranges(0), man, &mut 0).unwrap();
        assert_eq!((best.rating, best.score), (Rating::Wait, 50.0));
    }

    #[test]
    fn units_look_again_after_using_an_ability_that_isnt_their_best() {
        // Two unarmed men in the rifle's reach, the one it's on the further.
        let men = || soldier(Vec::new());
        let mut w = battle(&[1, 2, 2], vec![banzai(), men(), men()], at_war());
        for r in &mut w.organizations[1..] {
            r.formations[0].aggressive = false;
        }
        w.units[2].position = [14.0, 20.0];
        engage(
            &mut w,
            0,
            vec![Piece::Organization(2), Piece::Organization(1)],
        );
        w.units[0].target = Some(Target::Unit(2));
        let mut rifle_only = w.clone();
        rifle_only.units[0]
            .fighter
            .as_mut()
            .unwrap()
            .weapons
            .truncate(1);
        w.tick();
        assert_eq!(w.units[0].target, Some(Target::Unit(2)));
        assert!(w.units[2].health < 100.0);
        // Waiting on the rifle, 50, scores below the charge's best, 111,
        // so it looks round again and takes the nearer.
        run(&mut w, 1.0);
        assert_eq!(w.units[0].target, Some(Target::Unit(1)));
        // With the rifle alone it keeps on the one it had.
        run(&mut rifle_only, 1.0);
        assert_eq!(rifle_only.units[0].target, Some(Target::Unit(2)));
    }

    #[test]
    fn abilities_need_their_properties_levels_and_bombarding() {
        let mut w = battle(
            &[1, 2],
            vec![soldier(vec![rifle(12.0, 10.0)]), soldier(Vec::new())],
            at_war(),
        );
        let man = Target::Unit(1);
        fn gun(w: &mut crate::World) -> &mut Weapon {
            &mut w.units[0].fighter_mut().weapons[0]
        }
        assert!(w.choose(0, &w.ranges(0), man, &mut 0).is_some());
        gun(&mut w).choice.requires = vec![Id::from("tech_napalm")];
        assert!(w.choose(0, &w.ranges(0), man, &mut 0).is_none());
        w.grant(1, Id::from("tech_napalm"));
        assert!(w.choose(0, &w.ranges(0), man, &mut 0).is_some());
        gun(&mut w).choice.levels = [Some(1), None];
        assert!(w.choose(0, &w.ranges(0), man, &mut 0).is_none());
        w.organizations[0].level = 1;
        assert!(w.choose(0, &w.ranges(0), man, &mut 0).is_some());
        gun(&mut w).choice.levels = [None, Some(0)];
        assert!(w.choose(0, &w.ranges(0), man, &mut 0).is_none());
        gun(&mut w).choice.levels = [None; 2];
        w.organizations[0].task.bombarding = true;
        assert!(w.choose(0, &w.ranges(0), man, &mut 0).is_none());
        gun(&mut w).bombard = true;
        assert!(w.choose(0, &w.ranges(0), man, &mut 0).is_some());
    }

    #[test]
    fn units_use_one_ability_at_a_time() {
        let lasting = |amount| {
            let mut gun = rifle(12.0, amount);
            gun.choice.lasts = 1.0;
            gun.choice.bonus.use_now = 1.0;
            gun
        };
        let mut w = battle(
            &[1, 2],
            vec![
                soldier(vec![lasting(10.0), lasting(5.0)]),
                soldier(Vec::new()),
            ],
            at_war(),
        );
        w.organizations[1].formations[0].aggressive = false;
        w.tick();
        w.tick();
        // Both are ready: on a tie the shorter range wins, and with them
        // the same, a coin.
        let fired = w.units[0].shot.unwrap().1;
        assert_eq!(w.units[1].health, 100.0 - [10.0, 5.0][fired]);
        run(&mut w, 0.9);
        assert_eq!(w.units[1].health, 100.0 - [10.0, 5.0][fired]);
        run(&mut w, 0.2);
        assert_eq!(w.units[1].health, 85.0);
    }

    #[test]
    fn ties_go_to_the_higher_priority_then_the_shorter_range() {
        let mut w = battle(
            &[1, 2],
            vec![
                soldier(vec![rifle(12.0, 10.0), rifle(11.0, 10.0)]),
                soldier(Vec::new()),
            ],
            at_war(),
        );
        engage(&mut w, 0, vec![Piece::Organization(1)]);
        let man = Target::Unit(1);
        assert_eq!(w.choose(0, &w.ranges(0), man, &mut 0).unwrap().weapon, 1);
        // A higher priority wins even where it scores the same.
        let gun = &mut w.units[0].fighter_mut().weapons[0];
        gun.choice = choice(1.0, [1.0, 0.0, 1.0], [0.0; 3]);
        assert_eq!(w.choose(0, &w.ranges(0), man, &mut 0).unwrap().weapon, 0);
        // Of those to go after it with, the longer range.
        w.units[1].position = [10.0, 26.0];
        let gun = &mut w.units[0].fighter_mut().weapons[0];
        gun.choice = choice(0.0, [1.0; 3], [0.0; 3]);
        let best = w.choose(0, &w.ranges(0), man, &mut 0).unwrap();
        assert_eq!((best.weapon, best.rating), (0, Rating::MoveIntoRange));
    }

    #[test]
    fn units_take_on_aggressive_enemies_first_and_what_cant_be_taken_last() {
        // A passive armed enemy nearer, an aggressive one further, and a
        // house that can be neither captured nor destroyed nearest.
        let rifles = || soldier(vec![rifle(4.0, 1.0)]);
        let mut w = battle(
            &[1, 2, 2],
            vec![soldier(vec![rifle(30.0, 10.0)]), rifles(), rifles()],
            at_war(),
        );
        w.organizations[1].formations[0].aggressive = false;
        let mut house = building(20, 2, [16.0, 10.0]);
        house.fighter.destructible = false;
        w.add_buildings(&[house]);
        engage(&mut w, 0, vec![Piece::Organization(1)]);
        w.tick();
        assert_eq!(w.units[0].target, Some(Target::Unit(2)));
        // And sticks with it while it's engaged with it, even once it's
        // no longer aggressive.
        engage(
            &mut w,
            0,
            vec![Piece::Organization(1), Piece::Organization(2)],
        );
        w.organizations[2].formations[0].aggressive = false;
        run(&mut w, 1.0);
        assert_eq!(w.units[0].target, Some(Target::Unit(2)));
        // Once it's gone it picks afresh when it next decides, the house
        // last...
        w.units[2].die(w.time);
        run(&mut w, 0.6);
        assert_eq!(w.units[0].target, Some(Target::Unit(1)));
        // ...and only as what its regiment's engaged with.
        w.units[1].die(w.time);
        w.organizations[0].engaged.clear();
        w.organizations[0].formations[0].aggressive = false;
        engage(&mut w, 0, vec![Piece::Organization(1)]);
        run(&mut w, 0.6);
        assert_eq!(w.units[0].target, None);
        engage(&mut w, 0, vec![Piece::Building(0)]);
        run(&mut w, 0.6);
        assert_eq!(w.units[0].target, Some(Target::Building(0)));
    }

    #[test]
    fn units_look_for_targets_round_their_regiments_own_position() {
        let mut w = battle(
            &[1, 2],
            vec![soldier(vec![rifle(30.0, 10.0)]), soldier(Vec::new())],
            at_war(),
        );
        w.organizations[1].formations[0].aggressive = false;
        // Its man has chased out to 10,36, its regiment's own position
        // staying at 2,2; the enemy is 3 from him but 37.9 from that.
        put_organization(&mut w, 0, [2.0, 2.0]);
        w.units[0].position = [10.0, 36.0];
        w.units[1].position = [10.0, 39.0];
        engage(&mut w, 0, vec![Piece::Organization(1)]);
        assert!(w.decide_attack(0, &mut 0).is_none());
        // It counts once its soft shape reaches within the 34.
        w.units[1].fighter_mut().soft = tgdata::Shape::Circle { radius: 4.0 };
        let decided = w.decide_attack(0, &mut 0).map(|(t, _)| t);
        assert_eq!(decided, Some(Target::Unit(1)));
    }

    #[test]
    fn units_pass_over_what_isnt_targetable() {
        let mut w = battle(
            &[1, 2],
            vec![soldier(vec![rifle(30.0, 10.0)]), soldier(Vec::new())],
            at_war(),
        );
        w.organizations[1].formations[0].aggressive = false;
        engage(&mut w, 0, vec![Piece::Organization(1)]);
        w.units[1].fighter_mut().targetable = false;
        assert!(w.decide_attack(0, &mut 0).is_none());
        w.units[1].fighter_mut().targetable = true;
        let decided = w.decide_attack(0, &mut 0).map(|(t, _)| t);
        assert_eq!(decided, Some(Target::Unit(1)));
    }

    #[test]
    fn standing_regiments_look_round_them_again_only_once_a_second() {
        let men = || soldier(Vec::new());
        let mut w = battle(
            &[1, 2, 2],
            vec![soldier(vec![rifle(12.0, 10.0)]), men(), men()],
            at_war(),
        );
        for r in &mut w.organizations[1..] {
            r.formations[0].aggressive = false;
        }
        // The second enemy's man starts beyond its operational range of
        // 34, his regiment's own position within it.
        w.units[2].position = [10.0, 50.0];
        engage(
            &mut w,
            0,
            vec![Piece::Organization(1), Piece::Organization(2)],
        );
        w.tick();
        assert_eq!(w.units[0].target, Some(Target::Unit(1)));
        let listed = |w: &crate::World| w.organizations[0].candidates.as_ref().map(|c| c.0);
        let first = listed(&w).unwrap();
        // Its first gone and the second come near, it sees nothing to take
        // on till its list is a second old.
        w.units[1].die(w.time);
        w.units[2].position = [10.0, 18.0];
        run_until(&mut w, 1.5, |w| w.units[0].target == Some(Target::Unit(2)));
        assert_eq!(listed(&w), Some(first + 1.0));
        // On the move, it looks afresh every time.
        w.units[2].die(w.time);
        move_to(&mut w, 1, 0, [30.0, 10.0]);
        w.plan_pending();
        run(&mut w, 1.0);
        assert_eq!(listed(&w), None);
    }

    #[test]
    fn units_joining_a_fight_wait_for_their_regiment_to_hand_out_a_target() {
        let mut w = battle(
            &[1, 2],
            vec![soldier(vec![rifle(12.0, 10.0)]), soldier(Vec::new())],
            at_war(),
        );
        w.organizations[1].formations[0].aggressive = false;
        // Engaged without its man there to be handed anything, as one
        // landing after the fight's begun.
        w.time = crate::TICK;
        w.organizations[0].engaged = vec![Piece::Organization(1)];
        run(&mut w, 0.5);
        assert_eq!(w.units[0].target, None);
        // Its regiment hands out a target once a second.
        run_until(&mut w, 0.6, |w| w.units[0].target == Some(Target::Unit(1)));
    }

    #[test]
    fn units_take_on_the_lowest_tier_only_as_their_regiment_hands_it_out() {
        // Two houses that can be neither captured nor destroyed, the
        // nearer not the one handed out.
        let mut w = siege(&[]);
        let houses = [building(20, 2, [16.0, 10.0]), building(21, 2, [24.0, 10.0])];
        w.add_buildings(&houses.map(|mut h| {
            h.fighter.destructible = false;
            h
        }));
        engage(&mut w, 0, vec![Piece::Building(1), Piece::Building(0)]);
        w.tick();
        assert_eq!(w.units[0].target, Some(Target::Building(1)));
    }

    #[test]
    fn armed_buildings_rank_below_aggressive_enemies() {
        let mut w = battle(
            &[1, 2],
            vec![
                soldier(vec![rifle(30.0, 1.0)]),
                soldier(vec![rifle(4.0, 1.0)]),
            ],
            at_war(),
        );
        let mut pillbox = building(20, 2, [16.0, 10.0]);
        pillbox.fighter.weapons = vec![rifle(4.0, 1.0)];
        w.add_buildings(&[pillbox]);
        engage(&mut w, 0, vec![Piece::Building(0), Piece::Organization(1)]);
        w.tick();
        assert_eq!(w.units[0].target, Some(Target::Unit(1)));
    }

    #[test]
    fn units_turn_on_an_enemy_that_hits_them_if_it_rates_better() {
        let mut w = battle(
            &[1, 2, 2],
            vec![
                soldier(vec![rifle(30.0, 1.0)]),
                soldier(Vec::new()),
                soldier(vec![rifle(30.0, 10.0)]),
            ],
            at_war(),
        );
        for r in &mut w.organizations[1..] {
            r.formations[0].aggressive = false;
        }
        engage(
            &mut w,
            0,
            vec![Piece::Organization(1), Piece::Organization(2)],
        );
        engage(&mut w, 2, vec![Piece::Organization(0)]);
        w.units[0].target = Some(Target::Unit(1));
        w.tick();
        // It fires on the one it had, and is hit by the other.
        assert_eq!(w.units[1].health, 99.0);
        assert_eq!(w.units[0].health, 90.0);
        assert_eq!(w.units[0].target, Some(Target::Unit(1)));
        // Both now rate waiting, but what fires on it gets its 0.5 more.
        let mut locked = w.clone();
        w.tick();
        assert_eq!(w.units[0].target, Some(Target::Unit(2)));
        // Locked by a trigger, it doesn't turn.
        let id = locked.units[0].id;
        locked.triggers.locks.things.insert(id);
        locked.tick();
        assert_eq!(locked.units[0].target, Some(Target::Unit(1)));
    }

    #[test]
    fn units_turn_only_on_what_hits_them_in_an_attack() {
        let mut w = battle(
            &[1, 2, 2],
            vec![
                soldier(vec![rifle(30.0, 1.0)]),
                soldier(Vec::new()),
                soldier(vec![rifle(30.0, 10.0)]),
            ],
            at_war(),
        );
        for r in &mut w.organizations[1..] {
            r.formations[0].aggressive = false;
        }
        engage(
            &mut w,
            0,
            vec![Piece::Organization(1), Piece::Organization(2)],
        );
        engage(&mut w, 2, vec![Piece::Organization(0)]);
        w.units[0].target = Some(Target::Unit(1));
        w.tick();
        // Had the other's hit been a bombardment's or a reaction's, it
        // would keep to the one it had.
        for used in [crate::UseKind::Bombardment, crate::UseKind::Reaction] {
            let mut hit = w.clone();
            hit.units[0].struck.as_mut().unwrap().used = used;
            hit.tick();
            assert_eq!(hit.units[0].target, Some(Target::Unit(1)), "{used:?}");
        }
        w.tick();
        assert_eq!(w.units[0].target, Some(Target::Unit(2)));
    }

    /// Player 1's pair of riflemen reaching 30 at 9,10 and 11,10, and
    /// player 2's riflemen in regiments of their own, aggressive, at 10,20
    /// and 10,30.
    #[test]
    fn an_enchanting_ability_waits_while_it_has_nothing_to_give() {
        let mut w = pair_against_two();
        let stun = tgdata::Does::Give {
            property: Id::from("stunned"),
            seconds: 5.0,
        };
        for u in [0, 1] {
            let gun = &mut w.units[u].fighter_mut().weapons[0];
            gun.hits.push(tgdata::WeaponHit {
                targets: Default::default(),
                on_user: false,
                does: stun.clone(),
            });
        }
        let enemy = Target::Unit(2);
        assert_eq!(w.rate(0, 0, 30.0, enemy), Some(Rating::UseNow));
        w.units[2].properties.push(crate::Held {
            property: Id::from("stunned"),
            until: f32::INFINITY,
            by: None,
        });
        // An ability that only gives it as an effect fires all the same.
        assert_eq!(w.rate(0, 0, 30.0, enemy), Some(Rating::UseNow));
        for u in [0, 1] {
            w.units[u].fighter_mut().weapons[0].enchanting = true;
        }
        assert_eq!(w.rate(0, 0, 30.0, enemy), Some(Rating::Wait));
        // Nor while a regiment-mate is in the middle of using it on it.
        w.units[2].properties.clear();
        assert_eq!(w.rate(0, 0, 30.0, enemy), Some(Rating::UseNow));
        w.units[1].using = Some(crate::Use {
            weapon: 0,
            target: crate::UseOn::Thing(enemy),
            at: w.units[2].position,
        });
        assert_eq!(w.rate(0, 0, 30.0, enemy), Some(Rating::Wait));
        assert_eq!(w.rate(0, 0, 30.0, Target::Unit(3)), Some(Rating::UseNow));
        // Or once its shot's gone off, till its use is over.
        w.units[1].using = None;
        w.units[1].shot = Some((w.time, 0));
        w.units[1].shot_at = Some(crate::ShotAt::Thing(enemy));
        w.units[1].used_till = w.time + 5.0 * crate::TICK;
        assert_eq!(w.rate(0, 0, 30.0, enemy), Some(Rating::Wait));
        w.units[1].used_till = w.time;
        assert_eq!(w.rate(0, 0, 30.0, enemy), Some(Rating::UseNow));
    }

    fn pair_against_two() -> crate::World {
        let man = |id, at| {
            let mut m = member(id, at, 2.0);
            m.fighter = Some(soldier(vec![rifle(30.0, 1.0)]));
            m
        };
        let mut ours = organization(1, "squad", 1, man(2, [9.0, 10.0]));
        ours.members.push(man(3, [11.0, 10.0]));
        ours.formations[0].offsets = vec![[-1.0, 0.0], [1.0, 0.0]];
        let mut near = organization(4, "squad", 2, man(5, [10.0, 20.0]));
        let mut far = organization(6, "squad", 2, man(7, [10.0, 30.0]));
        for o in [&mut ours, &mut near, &mut far] {
            (o.operational_range, o.control_range) = (Some(34.0), Some(18.0));
            o.formations[0].aggressive = true;
        }
        let pathing = tgmap::Pathing::uniform(40, tgmap::Domain::Land);
        let mut w = crate::World::from_organizations(at_war(), pathing, &[ours, near, far]);
        w.rules.engage_reaction = 0.0;
        w
    }

    #[test]
    fn units_favour_an_enemy_attacking_one_of_their_regiment() {
        let mut w = pair_against_two();
        engage(
            &mut w,
            0,
            vec![Piece::Organization(1), Piece::Organization(2)],
        );
        let picked = |w: &crate::World| w.decide_attack(0, &mut 0).map(|(t, _)| t);
        assert_eq!(picked(&w), Some(Target::Unit(2)));
        // The further one, shooting at its comrade, gets the 0.5 more.
        w.units[3].target = Some(Target::Unit(1));
        assert_eq!(picked(&w), Some(Target::Unit(3)));
    }

    #[test]
    fn units_leave_what_they_found_no_way_to_out_of_their_pick() {
        // `combat#unreachable-left-out`
        let mut w = pair_against_two();
        engage(
            &mut w,
            0,
            vec![Piece::Organization(1), Piece::Organization(2)],
        );
        let picked = |w: &crate::World| w.decide_attack(0, &mut 0).map(|(t, _)| t);
        assert_eq!(picked(&w), Some(Target::Unit(2)));
        w.remember_out_of_reach(0, Target::Unit(2));
        assert_eq!(picked(&w), Some(Target::Unit(3)));
        // Its own target too, and with nothing else it picks none.
        w.units[0].target = Some(Target::Unit(3));
        w.remember_out_of_reach(0, Target::Unit(3));
        assert_eq!(picked(&w), None);
    }

    #[test]
    fn units_turn_on_an_enemy_they_run_into_if_it_rates_better() {
        let rifles = || soldier(vec![rifle(4.0, 1.0)]);
        let mut w = battle(
            &[1, 2, 2],
            vec![soldier(vec![rifle(12.0, 10.0)]), rifles(), rifles()],
            at_war(),
        );
        w.units[1].position = [10.0, 35.0];
        w.units[2].position = [10.0, 18.0];
        engage(
            &mut w,
            0,
            vec![Piece::Organization(1), Piece::Organization(2)],
        );
        // Going after an aggressive enemy, it keeps after it...
        w.units[0].target = Some(Target::Unit(1));
        w.units[0].closing = Some(12.0);
        let decided = w.decide_attack(0, &mut 0).unwrap();
        assert_eq!(
            (decided.0, decided.1.rating),
            (Target::Unit(1), Rating::MoveIntoRange)
        );
        // ...until it runs into one it can fire on where it is.
        w.units[0].met = Some(Target::Unit(2));
        let decided = w.decide_attack(0, &mut 0).unwrap();
        assert_eq!(
            (decided.0, decided.1.rating),
            (Target::Unit(2), Rating::UseNow)
        );
        // One further off than its target is ignored, though shooting at
        // it gives it 0.5 more.
        w.units[1].position = [10.0, 16.0];
        w.units[2].target = Some(Target::Unit(0));
        let decided = w.decide_attack(0, &mut 0).unwrap();
        assert_eq!(decided.0, Target::Unit(1));
    }

    #[test]
    fn units_wait_a_moment_once_engaged_before_deciding() {
        let mut w = battle(
            &[1, 2],
            vec![soldier(vec![rifle(12.0, 10.0)]), soldier(Vec::new())],
            at_war(),
        );
        w.organizations[1].formations[0].aggressive = false;
        let first_shot = |mut w: crate::World, reaction: f32| {
            w.rules.engage_reaction = reaction;
            let mut ticks = 0;
            while w.units[1].health == 100.0 && ticks < 2 * crate::testing::steps_in(10.0) {
                w.tick();
                ticks += 1;
            }
            ticks
        };
        // Engaged on the first tick, it fires on the next with no pause,
        // and some time in the next 10 s with one.
        assert_eq!(first_shot(w.clone(), 0.0), 2);
        let ticks = first_shot(w, 10.0);
        assert!(
            (3..=2 + crate::testing::steps_in(10.0)).contains(&ticks),
            "{ticks}"
        );
    }

    #[test]
    fn units_wait_a_moment_for_their_next_target_but_not_to_change_one() {
        let mut w = battle(
            &[1, 2, 2],
            vec![
                soldier(vec![rifle(12.0, 10.0)]),
                soldier(Vec::new()),
                soldier(Vec::new()),
            ],
            at_war(),
        );
        for r in &mut w.organizations[1..] {
            r.formations[0].aggressive = false;
        }
        w.rules.engage_reaction = 10.0;
        engage(
            &mut w,
            0,
            vec![Piece::Organization(1), Piece::Organization(2)],
        );
        let ready = |w: &mut crate::World| {
            (w.units[0].busy, w.units[0].fired_ago[0]) = (0.0, f32::INFINITY);
        };
        w.units[2].position = [10.0, 18.0];
        // Done with one target, it waits before taking on the next.
        let mut done = w.clone();
        done.units[0].target = Some(Target::Unit(1));
        done.units[1].die(done.time);
        ready(&mut done);
        done.tick();
        assert_eq!(done.units[0].target, Some(Target::Unit(2)));
        assert_eq!(done.units[2].health, 100.0);
        assert!(done.units[0].busy > done.time);
        // Drawn off one it's going after, it fires on the other at once.
        w.units[1].position = [10.0, 35.0];
        (w.units[0].target, w.units[0].closing) = (Some(Target::Unit(1)), Some(12.0));
        ready(&mut w);
        w.tick();
        assert_eq!(w.units[0].target, Some(Target::Unit(2)));
        assert_eq!(w.units[2].health, 90.0);
    }

    #[test]
    fn waiting_units_decide_again_once_recharged_or_after_a_while() {
        let mut w = battle(
            &[1, 2],
            vec![soldier(vec![rifle(12.0, 10.0)]), soldier(Vec::new())],
            at_war(),
        );
        w.organizations[1].formations[0].aggressive = false;
        // Engaged on the first tick, it fires on the next.
        w.tick();
        w.tick();
        assert_eq!(w.units[1].health, 90.0);
        // With 2 s to recharge it holds for 0.6 s...
        w.tick();
        let held = w.units[0].busy - w.units[0].decided;
        w.units[0].busy = 0.0;
        // ...and for less when it's sooner ready.
        w.units[0].fired_ago[0] = 1.75;
        w.tick();
        let sooner = 0.25 - crate::TICK;
        assert_eq!([held, w.units[0].busy - w.units[0].decided], [0.6, sooner]);
    }

    #[test]
    fn units_go_from_one_target_to_the_next_then_back_to_their_place() {
        let mut w = battle(
            &[1, 2, 2],
            vec![
                soldier(vec![rifle(2.0, 100.0)]),
                soldier(Vec::new()),
                soldier(Vec::new()),
            ],
            at_war(),
        );
        for r in &mut w.organizations[1..] {
            r.formations[0].aggressive = false;
        }
        w.units[2].position = [16.0, 22.0];
        engage(
            &mut w,
            0,
            vec![Piece::Organization(1), Piece::Organization(2)],
        );
        let mut ticks = 0;
        while w.units[1].alive() {
            w.tick();
            ticks += 1;
            assert!(ticks < 100);
        }
        let place = [10.0, 10.0];
        let there = crate::distance(w.units[0].position, place);
        run(&mut w, 0.3);
        // It took on the next from where it was, not heading back first.
        assert_eq!(w.units[0].target, Some(Target::Unit(2)));
        assert!(crate::distance(w.units[0].position, place) >= there);
        run(&mut w, 10.0);
        assert!(!w.units[2].alive());
        // Back within reach of its place, which is arriving.
        let back = crate::distance(w.units[0].position, place) < crate::EXACT_REACH;
        assert!(back && w.units[0].closing.is_none());
    }

    /// Player 1's rifleman reaching 30 standing alone at 10,10, and player
    /// 2's soldiers, as `fighters` have them, 10 apart to his north, none
    /// aggressive.
    fn lone_rifleman(fighters: Vec<tgdata::Fighter>) -> crate::World {
        let mut owners = vec![1];
        owners.extend(fighters.iter().map(|_| 2));
        let mut all = vec![soldier(vec![rifle(30.0, 10.0)])];
        all.extend(fighters);
        let mut w = battle(&owners, all, at_war());
        w.organizations[0].template = w.units[0].template.clone();
        assert!(w.lone(0));
        for r in &mut w.organizations[1..] {
            r.formations[0].aggressive = false;
        }
        w
    }

    /// Player 1's lone unit attacking the unit at `v` itself.
    fn attack_unit(v: usize) -> crate::Command {
        crate::Command::Pursue {
            organization: 0,
            enemy: Piece::Organization(v),
            unit: Some(v),
        }
    }

    /// Player 1's unit standing alone at 10,10 armed with `weapon`, and
    /// player 2's regiment of two unarmed men at 4,40 and 16,40 around its
    /// position at 10,40, out of reach of a weapon reaching 20.
    fn lone_against_regiment(weapon: Weapon) -> crate::World {
        let mut lone = member(2, [10.0, 10.0], 2.0);
        lone.fighter = Some(soldier(vec![weapon]));
        let mut one = organization(1, "soldier", 1, lone);
        let man = |id, at| {
            let mut m = member(id, at, 2.0);
            m.fighter = Some(soldier(Vec::new()));
            m
        };
        let mut two = organization(3, "squad", 2, man(4, [4.0, 40.0]));
        two.members.push(man(5, [16.0, 40.0]));
        two.formations[0].offsets = vec![[-6.0, 0.0], [6.0, 0.0]];
        for o in [&mut one, &mut two] {
            (o.operational_range, o.control_range) = (Some(34.0), Some(18.0));
        }
        let pathing = tgmap::Pathing::uniform(40, tgmap::Domain::Land);
        let mut w = crate::World::from_organizations(at_war(), pathing, &[one, two]);
        assert!(w.lone(0) && !w.lone(1));
        put_organization(&mut w, 1, [10.0, 40.0]);
        w
    }

    #[test]
    fn lone_units_ordered_at_a_whole_regiment_fire_at_its_position() {
        let mut w = lone_against_regiment(rifle(20.0, 10.0));
        w.apply(1, pursue(0, 1)).unwrap();
        run(&mut w, 10.0);
        // It closed in and fired, but at the regiment, not either man.
        assert!(w.units[0].fired_ago[0] < 10.0);
        assert!(crate::distance(w.units[0].position, [10.0, 40.0]) <= 21.0);
        assert_eq!(w.units[0].target, None);
        assert_eq!(
            w.organizations[0].order,
            crate::Order::Pursue(Piece::Organization(1))
        );
        assert_eq!((w.units[1].health, w.units[2].health), (100.0, 100.0));
    }

    #[test]
    fn area_shots_at_a_regiment_catch_its_members_near_the_spot() {
        let grenade = Weapon {
            area: 7.0,
            ..rifle(20.0, 10.0)
        };
        let mut w = lone_against_regiment(grenade);
        w.units[2].position = [30.0, 40.0];
        w.apply(1, pursue(0, 1)).unwrap();
        run(&mut w, 10.0);
        assert!(w.units[1].health < 100.0);
        assert_eq!(w.units[2].health, 100.0);
    }

    #[test]
    fn lone_units_keep_after_a_regiment_till_its_last_unit_dies() {
        let mut w = lone_against_regiment(rifle(20.0, 10.0));
        w.apply(1, pursue(0, 1)).unwrap();
        run(&mut w, 3.0);
        let ticks = w.time;
        w.units[1].die(ticks);
        run(&mut w, 3.0);
        // It never moves on to the one left.
        assert_eq!(w.units[0].target, None);
        assert_eq!(
            w.organizations[0].order,
            crate::Order::Pursue(Piece::Organization(1))
        );
        w.units[2].die(ticks);
        run(&mut w, 3.0);
        assert_eq!(w.organizations[0].order, crate::Order::Move);
        assert!(!w.units[0].moving());
    }

    #[test]
    fn lone_units_closing_on_a_regiment_are_drawn_off_by_a_hit_that_rates_better() {
        let mut w = lone_against_regiment(rifle(20.0, 10.0));
        w.apply(1, pursue(0, 1)).unwrap();
        run(&mut w, 0.5);
        assert!(w.units[0].moving());
        w.units[2].fighter = Some(soldier(vec![rifle(1.0, 1.0)]));
        w.units[2].target = Some(Target::Unit(0));
        hit_by(&mut w, 0, 2);
        run_until(&mut w, 1.0, |w| w.units[0].target == Some(Target::Unit(2)));
        assert_eq!(w.organizations[0].order, crate::Order::Move);
    }

    #[test]
    fn lone_units_that_cant_move_ordered_at_a_regiment_are_drawn_off_too() {
        let mut w = lone_against_regiment(rifle(40.0, 10.0));
        w.units[0].speed_max = 0.0;
        w.apply(1, pursue(0, 1)).unwrap();
        w.units[2].fighter = Some(soldier(vec![rifle(40.0, 1.0)]));
        w.units[2].target = Some(Target::Unit(0));
        hit_by(&mut w, 0, 2);
        w.tick();
        assert_eq!(w.units[0].target, Some(Target::Unit(2)));
        assert_eq!(w.organizations[0].order, crate::Order::Move);
        assert_eq!(w.units[2].health, 90.0);
    }

    #[test]
    fn lone_units_after_a_regiment_are_engaged_and_dont_fidget_between_shots() {
        let mut w = lone_against_regiment(rifle(20.0, 10.0));
        w.apply(1, pursue(0, 1)).unwrap();
        // Closing in counts, as it does on a thing.
        run(&mut w, 0.5);
        assert!(w.units[0].moving() && w.unit_engaged(0));
        run_until(&mut w, 10.0, |w| w.units[0].fired_ago[0] < 1.0);
        run(&mut w, 1.0);
        assert!(w.unit_engaged(0) && w.units[0].fired_in_fight);
        assert_eq!(
            w.shots_at(Target::Unit(0)),
            Some(w.organizations[1].banner.at)
        );
    }

    /// [`lone_against_regiment`] with a 2 m grenade reaching 40 on a
    /// turret turning 90° a second from pointing behind, a tick into
    /// turning toward the regiment it was ordered to attack.
    fn turning_on_regiment() -> crate::World {
        let grenade = Weapon {
            aimed_by: Some(0),
            area: 2.0,
            ..rifle(40.0, 10.0)
        };
        let mut w = lone_against_regiment(grenade);
        let fighter = w.units[0].fighter_mut();
        fighter.turrets = vec![tgdata::Turret {
            turn_rate: 90f32.to_radians(),
            sweep: std::f32::consts::TAU,
            start: std::f32::consts::PI,
            reset: None,
            offset: [0.0; 2],
            node: None,
        }];
        w.apply(1, pursue(0, 1)).unwrap();
        w.tick();
        let on = crate::Use {
            weapon: 0,
            target: crate::UseOn::Regiment(1),
            at: w.organizations[1].banner.at,
        };
        assert_eq!(w.units[0].using, Some(on));
        w
    }

    /// Moves player 2's regiment to `to`, its leader there and its other
    /// man at `other`.
    fn shift_regiment(w: &mut crate::World, to: [f32; 2], other: [f32; 2]) {
        (w.units[1].position, w.units[2].position) = (to, other);
        put_organization(w, 1, to);
    }

    #[test]
    fn lone_units_turning_on_a_regiment_follow_it_and_fire_where_it_is_then() {
        let mut w = turning_on_regiment();
        run(&mut w, 0.5);
        shift_regiment(&mut w, [30.0, 30.0], [10.0, 40.0]);
        let yaw = w.units[0].turrets[0].yaw;
        w.tick();
        // Still the same use, the turret turning on.
        assert!(w.units[0].using.is_some_and(|u| u.weapon == 0));
        assert_ne!(w.units[0].turrets[0].yaw, yaw);
        run_until(&mut w, 3.0, |w| w.units[0].shot.is_some());
        assert!(w.units[0].using.is_none());
        // It went off where the regiment had got to, catching the man
        // there and not the one left where it stood.
        assert!(w.units[1].health < 100.0);
        assert_eq!(w.units[2].health, 100.0);
    }

    #[test]
    fn a_regiment_wiped_out_as_the_turret_turns_is_shot_where_it_stood_as_the_use_started() {
        let fire = |area: f32| {
            let mut w = turning_on_regiment();
            w.units[0].fighter_mut().weapons[0].area = area;
            let started = w.units[0].using.unwrap().at;
            run(&mut w, 0.5);
            shift_regiment(&mut w, [30.0, 30.0], [10.0, 40.0]);
            w.kill(1);
            w.kill(2);
            run_until(&mut w, 3.0, |w| w.units[0].using.is_none());
            (w.units[0].shot_at, started)
        };
        let (shot_at, started) = fire(2.0);
        assert_eq!(shot_at, Some(crate::ShotAt::Regiment(1, started)));
        // One that can't be fired at the ground fires nothing.
        assert_eq!(fire(0.0).0, None);
    }

    #[test]
    fn projectiles_fired_at_a_regiment_land_on_it_only_while_some_of_it_is_left() {
        let land = |wiped: bool| {
            let shell = Weapon {
                flight: Some(tgdata::Flight {
                    kind: tgdata::FlightKind::Straight,
                    speed: 5.0,
                    life: 0.0,
                }),
                area: 2.0,
                ..rifle(40.0, 10.0)
            };
            let mut w = lone_against_regiment(shell);
            w.apply(1, pursue(0, 1)).unwrap();
            run_until(&mut w, 5.0, |w| !w.flying.is_empty());
            assert_eq!(w.flying[0].regiment, Some(1));
            if wiped {
                w.kill(1);
                w.kill(2);
            }
            run_until(&mut w, 10.0, |w| !w.landings.is_empty());
            (w.landings[0].clone(), w.organizations[1].banner.at)
        };
        // On the regiment where it is as the projectile lands.
        let (landed, banner) = land(false);
        assert_eq!(landed.target, crate::ShotAt::Regiment(1, banner));
        let (landed, _) = land(true);
        assert_eq!(landed.target, crate::ShotAt::Ground(landed.at));
    }

    #[test]
    fn a_shot_at_a_regiment_is_known_as_one_after_the_order_moves_on() {
        let mut w = turning_on_regiment();
        let one_man = crate::Command::Pursue {
            organization: 0,
            enemy: Piece::Organization(1),
            unit: Some(1),
        };
        w.apply(1, one_man).unwrap();
        assert_eq!(w.ordered_regiment(0), None);
        run_until(&mut w, 3.0, |w| w.units[0].shot.is_some());
        let at = w.organizations[1].banner.at;
        assert_eq!(w.units[0].shot_at, Some(crate::ShotAt::Regiment(1, at)));
        // Its sound goes there, not to the man it's now ordered at.
        assert_eq!(w.shots_at(Target::Unit(0)), Some(at));
    }

    #[test]
    fn a_regiment_moving_out_of_reach_as_the_turret_turns_leaves_the_ability_charged() {
        let mut w = turning_on_regiment();
        w.units[0].fighter_mut().weapons[0].choice.lasts = 1.0;
        run(&mut w, 0.5);
        shift_regiment(&mut w, [10.0, 60.0], [16.0, 60.0]);
        run_until(&mut w, 3.0, |w| w.units[0].using.is_none());
        // The shot didn't go off, but the use plays out.
        assert!(w.units[0].shot.is_none() && w.ready(0, 0));
        assert_eq!(w.units[0].used_till, w.time + 1.0 - crate::TICK);
        assert_eq!((w.units[1].health, w.units[2].health), (100.0, 100.0));
    }

    #[test]
    fn setting_off_drops_a_use_aimed_at_a_regiment() {
        let mut w = turning_on_regiment();
        let order = crate::Command::Move {
            organization: 0,
            to: [30.0, 10.0],
            facing: None,
        };
        w.apply(1, order).unwrap();
        run_until(&mut w, 2.0, |w| w.units[0].moving());
        assert!(w.units[0].using.is_none());
        let yaw = w.units[0].turrets[0].yaw;
        run(&mut w, 3.0);
        // The turret stays where it had got to, and the grenade charged.
        assert_eq!(w.units[0].turrets[0].yaw, yaw);
        assert!(w.units[0].shot.is_none() && w.ready(0, 0));
    }

    #[test]
    fn lone_units_with_nothing_for_a_regiment_itself_refuse_to_attack_it() {
        let mut rifle = rifle(20.0, 10.0);
        rifle.targets.excluded.push(Id::from("organization"));
        let mut w = lone_against_regiment(rifle);
        assert_eq!(w.apply(1, pursue(0, 1)), Err(crate::Refused::Unable));
        // Its men it can still attack.
        w.apply(1, attack_unit(1)).unwrap();
    }

    #[test]
    fn lone_units_fight_back_only_once_hit() {
        let mut w = lone_rifleman(vec![soldier(Vec::new())]);
        // Coming near starts nothing.
        run(&mut w, 2.0);
        assert!(w.organizations[0].engaged.is_empty());
        assert_eq!(w.units[1].health, 100.0);
        hit_by(&mut w, 0, 1);
        w.tick();
        assert_eq!(w.units[0].target, Some(Target::Unit(1)));
        assert_eq!(w.units[1].health, 90.0);
        assert!(w.organizations[0].engaged.is_empty());
    }

    #[test]
    fn lone_units_walking_under_a_move_order_dont_fight_back() {
        let mut w = lone_rifleman(vec![soldier(Vec::new())]);
        move_to(&mut w, 1, 0, [30.0, 10.0]);
        run(&mut w, 0.5);
        assert!(w.units[0].moving());
        hit_by(&mut w, 0, 1);
        run(&mut w, 1.0);
        assert_eq!(w.units[0].target, None);
        assert_eq!(w.units[1].health, 100.0);
    }

    #[test]
    fn lone_units_dont_take_on_another_once_their_target_is_gone() {
        let armed = || soldier(vec![rifle(1.0, 1.0)]);
        let mut w = lone_rifleman(vec![soldier(Vec::new()), armed()]);
        hit_by(&mut w, 0, 1);
        w.tick();
        assert_eq!(w.units[0].target, Some(Target::Unit(1)));
        let ticks = w.time;
        w.units[1].die(ticks);
        run(&mut w, 3.0);
        // The armed man 10 further on is left alone.
        assert_eq!(w.units[0].target, None);
        assert_eq!(w.units[2].health, 100.0);
    }

    #[test]
    fn lone_units_are_drawn_off_by_a_hit_from_one_that_rates_better() {
        let armed = || soldier(vec![rifle(1.0, 1.0)]);
        let mut w = lone_rifleman(vec![soldier(Vec::new()), armed()]);
        hit_by(&mut w, 0, 1);
        w.tick();
        assert_eq!(w.units[0].target, Some(Target::Unit(1)));
        // Both now rate waiting, but what fires on it gets its 0.5 more.
        w.units[2].target = Some(Target::Unit(0));
        hit_by(&mut w, 0, 2);
        run_until(&mut w, 3.0, |w| w.units[0].target == Some(Target::Unit(2)));
    }

    #[test]
    fn lone_units_that_cant_move_dont_fight_back() {
        let mut w = lone_rifleman(vec![soldier(Vec::new())]);
        w.units[0].speed_max = 0.0;
        hit_by(&mut w, 0, 1);
        run(&mut w, 1.0);
        assert_eq!(w.units[0].target, None);
        assert_eq!(w.units[1].health, 100.0);
    }

    #[test]
    fn lone_units_take_on_what_theyre_ordered_to_attack_at_once() {
        let mut w = lone_rifleman(vec![soldier(Vec::new())]);
        // A reaction wait would hold a regiment back for up to 10 s.
        w.rules.engage_reaction = 10.0;
        w.apply(1, attack_unit(1)).unwrap();
        w.tick();
        assert_eq!(w.units[0].target, Some(Target::Unit(1)));
        assert_eq!(w.units[1].health, 90.0);
        assert!(w.organizations[0].engaged.is_empty());
    }

    #[test]
    fn lone_units_go_after_what_theyre_ordered_to_attack_then_stand() {
        let mut w = lone_rifleman(vec![soldier(Vec::new())]);
        // 35 off, beyond its rifle's reach.
        w.units[1].position = [10.0, 45.0];
        put_organization(&mut w, 1, [10.0, 45.0]);
        w.units[1].health = 10.0;
        w.apply(1, attack_unit(1)).unwrap();
        w.tick();
        assert_eq!(w.units[0].target, Some(Target::Unit(1)));
        assert!(w.units[0].closing.is_some());
        run_until(&mut w, 20.0, |w| !w.units[1].alive());
        run(&mut w, 1.0);
        assert_eq!(w.organizations[0].order, crate::Order::Move);
        assert!(!w.units[0].moving());
    }

    #[test]
    fn lone_units_that_can_bombard_shell_what_theyre_ordered_to_attack() {
        let mut w = lone_rifleman(vec![soldier(Vec::new())]);
        let fighter = w.units[0].fighter_mut();
        fighter.weapons.push(crate::testing::mortar(30.0));
        w.apply(1, pursue(0, 1)).unwrap();
        assert!(w.organizations[0].task.bombard.is_some());
        assert_eq!(w.organizations[0].order, crate::Order::Move);
    }

    #[test]
    fn lone_units_that_can_bombard_shell_the_very_unit_theyre_ordered_to_attack() {
        let mut w = lone_rifleman(vec![soldier(Vec::new())]);
        let fighter = w.units[0].fighter_mut();
        fighter.weapons.push(crate::testing::mortar(30.0));
        let attack = crate::Command::Pursue {
            organization: 0,
            enemy: Piece::Organization(1),
            unit: Some(1),
        };
        w.apply(1, attack).unwrap();
        let shelled = w.organizations[0].task.bombard.map(|b| b.target);
        assert_eq!(shelled, Some(crate::Shelled::Unit(1)));
        let marked = w.marked_orders(0);
        let at = crate::queue::Aimed::Thing(Piece::Organization(1));
        assert_eq!(marked.iter().map(|m| m.at).collect::<Vec<_>>(), [at]);
    }

    #[test]
    fn lone_units_drawn_off_their_shelling_stand_once_the_fight_is_over() {
        let mut w = lone_rifleman(vec![soldier(Vec::new())]);
        let fighter = w.units[0].fighter_mut();
        fighter.weapons.push(crate::testing::mortar(40.0));
        let bombard = crate::Command::Bombard {
            organization: 0,
            target: crate::Shelled::Place([10.0, 40.0]),
        };
        w.apply(1, bombard).unwrap();
        run(&mut w, 2.0);
        assert!(w.units[0].shelling.is_some());
        w.units[1].health = 1000.0;
        hit_by(&mut w, 0, 1);
        run(&mut w, 1.0);
        assert_eq!(w.units[0].target, Some(Target::Unit(1)));
        let ticks = w.time;
        w.units[1].die(ticks);
        run(&mut w, 5.0);
        assert_eq!(w.organizations[0].task.bombard, None);
        assert_eq!(w.units[0].shelling, None);
    }

    #[test]
    fn lone_units_drawn_off_take_their_queued_orders_once_the_fight_is_over() {
        let armed = || soldier(vec![rifle(1.0, 1.0)]);
        let mut w = lone_rifleman(vec![soldier(Vec::new()), armed()]);
        // Beyond its rifle's reach, so the nearer one that hits it rates
        // better.
        w.units[1].position = [10.0, 70.0];
        put_organization(&mut w, 1, [10.0, 70.0]);
        w.units[2].health = 1000.0;
        w.apply(1, attack_unit(1)).unwrap();
        let then = crate::Command::Move {
            organization: 0,
            to: [40.0, 10.0],
            facing: None,
        };
        let queued = crate::Command::Queued {
            command: Box::new(then),
        };
        w.apply(1, queued).unwrap();
        w.tick();
        hit_by(&mut w, 0, 2);
        run(&mut w, 1.0);
        assert_eq!(w.units[0].target, Some(Target::Unit(2)));
        assert!(!w.units[0].moving());
        assert_eq!(w.organizations[0].queue.len(), 1);
        let ticks = w.time;
        w.units[2].die(ticks);
        run(&mut w, 1.0);
        assert!(w.organizations[0].queue.is_empty());
        assert!(w.units[0].moving());
    }

    #[test]
    fn lone_units_drawn_off_their_ordered_target_forget_it() {
        let armed = || soldier(vec![rifle(1.0, 1.0)]);
        let mut w = lone_rifleman(vec![soldier(Vec::new()), armed()]);
        w.units[1].health = 1000.0;
        w.apply(1, attack_unit(1)).unwrap();
        w.tick();
        assert_eq!(w.units[0].target, Some(Target::Unit(1)));
        w.units[2].target = Some(Target::Unit(0));
        hit_by(&mut w, 0, 2);
        run_until(&mut w, 3.0, |w| w.units[0].target == Some(Target::Unit(2)));
        assert_eq!(w.organizations[0].order, crate::Order::Move);
        let ticks = w.time;
        w.units[2].die(ticks);
        let health = w.units[1].health;
        run(&mut w, 5.0);
        assert_eq!(w.units[0].target, None);
        assert_eq!(w.units[1].health, health);
    }

    #[test]
    fn lone_units_with_no_way_to_what_hit_them_give_up_and_stand() {
        let mut w = lone_rifleman(vec![soldier(Vec::new())]);
        w.units[0].fighter = Some(soldier(vec![rifle(4.0, 10.0)]));
        // A wall right across the map between them.
        let row = tgmap::Tile::at([0.0, 15.0]).y;
        for x in 0..w.pathing.side as i32 {
            w.pathing.set_blocked(tgmap::Tile::new(x, row));
        }
        hit_by(&mut w, 0, 1);
        w.tick();
        assert_eq!(w.units[0].target, Some(Target::Unit(1)));
        run(&mut w, 3.0);
        assert_eq!(w.units[0].target, None);
        assert_eq!(w.units[0].closing, None);
        assert!(!w.units[0].moving());
        assert_eq!(w.units[1].health, 100.0);
    }

    #[test]
    fn lone_units_walking_under_an_attack_order_dont_fight_back() {
        let mut w = lone_rifleman(vec![soldier(Vec::new())]);
        let attack = crate::Command::Attack {
            organization: 0,
            to: [30.0, 10.0],
        };
        w.apply(1, attack).unwrap();
        run(&mut w, 0.5);
        assert!(w.units[0].moving());
        hit_by(&mut w, 0, 1);
        run(&mut w, 1.0);
        assert_eq!(w.units[0].target, None);
        assert_eq!(w.units[1].health, 100.0);
    }
}
