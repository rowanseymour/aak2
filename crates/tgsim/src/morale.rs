//! Organizations' morale: what wears it down and builds it back up, and
//! routing when it breaks.

use std::f32::consts::TAU;

use tgdata::{Id, MoraleEffect, PlaceScoring};

use crate::path;
use crate::{
    Notice, Order, Piece, Refused, Target, World, bearing, displacement, distance, dot, normalised,
    within_strictly,
};

/// Seconds a routing organization with nowhere to run waits before it
/// looks again.
const ROUT_RETRY: f32 = 2.0;

/// What an organization's morale has it doing.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Mind {
    /// As its orders have it.
    #[default]
    Steady,
    /// Running from the fight, to `to` once it's found somewhere, until
    /// the game time `until`. With nowhere yet, it looks again at game
    /// time `retry`.
    Routing {
        to: Option<[f32; 2]>,
        until: f32,
        retry: f32,
    },
    /// Got where it ran to, and pulling itself together until game time
    /// `until`.
    Reforming { until: f32 },
    /// Out of morale: it stands until its morale is back above its
    /// breakpoint.
    Exhausted,
}

impl Mind {
    /// The property its activity gives its organization, as the data names
    /// it. Exhausted isn't an activity, so gives none here
    /// ([`World::spent_state`]).
    pub fn property(&self) -> Option<&'static str> {
        match self {
            Mind::Steady | Mind::Exhausted => None,
            Mind::Routing { .. } => Some(tgdata::ROUTING),
            Mind::Reforming { .. } => Some(tgdata::REFORMING),
        }
    }
}

impl crate::Organization {
    pub fn routing(&self) -> bool {
        matches!(self.mind, Mind::Routing { .. })
    }

    /// Whether it's out of morale, whatever its morale has it doing.
    pub fn spent(&self) -> bool {
        self.morale_max > 0.0 && self.morale <= 0.0
    }

    /// Whether it has no formation: routing or chasing.
    pub fn broken(&self) -> bool {
        self.routing() || self.chasing()
    }
}

impl World {
    /// Whether the organization at `r` stands idle: steady, on no order but
    /// to stand, neither fighting nor on its way anywhere.
    fn idle(&self, r: usize) -> bool {
        let organization = &self.organizations[r];
        organization.mind == Mind::Steady
            && organization.order == Order::Move
            && organization.engaged.is_empty()
            && !self.underway(r)
    }

    /// Whether the organization at `r` is resting: idle with nothing else
    /// to do, neither guarding, bombarding, building, repairing, still
    /// arriving nor keeping up with what it was moved onto as that moves.
    /// An Exhausted one left alone is, even as its members walk to their
    /// places ([morale#exhausted-stops]).
    ///
    /// [morale#exhausted-stops]: ../../../docs/spec/morale.toml
    pub fn resting(&self, r: usize) -> bool {
        if self.organizations[r].mind == Mind::Exhausted {
            return self.at_rest(r);
        }
        self.at_rest(r)
            && !self.underway(r)
            && self.organizations[r].task.mending.is_none()
            && !self.company_moving(r)
    }

    /// Whether what the organization at `r` was moved onto is moving,
    /// which it shows as moving with, whether or not it's set off after
    /// it yet. A unit on its own shows as moving for as long as its
    /// order onto a thing that can move stands
    /// ([movement#lone-unit-onto-thing]).
    ///
    /// [movement#lone-unit-onto-thing]: ../../../docs/spec/movement.toml
    fn company_moving(&self, r: usize) -> bool {
        match self.organizations[r].task.follow {
            Some(piece) if self.lone(r) && self.can_move(piece) => true,
            Some(Piece::Organization(e)) => self.survivors(e).any(|u| self.units[u].moving()),
            _ => false,
        }
    }

    /// Whether the organization at `r` is, as a whole, resting, whatever
    /// its members are doing on their own: steady or Exhausted, on no order
    /// but to stand, out of any fight, with nothing else to do.
    pub(crate) fn at_rest(&self, r: usize) -> bool {
        let organization = &self.organizations[r];
        matches!(organization.mind, Mind::Steady | Mind::Exhausted)
            && organization.order == Order::Move
            && organization.engaged.is_empty()
            && organization.task.guard.is_none()
            && organization.task.explore.is_none()
            && !organization.task.bombarding
            && !organization.arriving
            && organization.unpacked_into.is_none()
            && !self.destroyed(r)
    }

    /// The property the organization at `r` holds for what it's doing, as
    /// the data names it: its morale's, else chasing's or resting's.
    pub fn state(&self, r: usize) -> Option<&'static str> {
        let organization = &self.organizations[r];
        let mind = organization.mind.property();
        let chasing = organization.chasing().then_some(tgdata::CHASING);
        (mind.or(chasing)).or_else(|| self.resting(r).then_some(tgdata::RESTING))
    }

    /// The Exhausted property the organization at `r` holds for being out
    /// of morale, alongside what [`World::state`] gives it.
    pub fn spent_state(&self, r: usize) -> Option<&'static str> {
        let organization = &self.organizations[r];
        (organization.spent() || organization.mind == Mind::Exhausted).then_some(tgdata::EXHAUSTED)
    }

    /// What the organization at `r` is doing, as the data's actor state id
    /// for it, e.g. `mind_resting`. Being Exhausted isn't one, but holds
    /// alongside it ([combat#exhausted-settings-unread]).
    ///
    /// [combat#exhausted-settings-unread]: ../../../docs/spec/combat.toml
    pub fn activity(&self, r: usize) -> &'static str {
        let organization = &self.organizations[r];
        let mending = organization.task.mending.filter(|_| !self.underway(r));
        match organization.mind {
            Mind::Routing { .. } => "mind_routing",
            _ if !organization.engaged.is_empty() => "mind_engaged",
            Mind::Exhausted => "mind_resting",
            Mind::Reforming { .. } => "mind_reforming",
            _ if organization.chasing() => "mind_chasing",
            _ if matches!(organization.order, Order::Pursue(_))
                && !organization.task.onto_enemy =>
            {
                "mind_attacking"
            }
            _ if organization.guarding() => "mind_guarding",
            _ if organization.task.bombard.is_some() || organization.task.bombarding => {
                "mind_bombard"
            }
            _ if organization.task.explore.is_some() => "mind_exploring",
            // Resting between legs, it shows as resting.
            _ if organization.task.rampage.is_some_and(|s| s.leg.is_some()) => "mind_rampaging",
            // These orders last until it's there, however often it's held up.
            _ if organization.order == Order::Run => "mind_retreating",
            _ if organization.order == Order::Attack => "mind_attacking",
            // Got where it was sent, it's unpacking until it has.
            _ if organization.task.unpack_at.is_some()
                && !self.underway(r)
                && organization.route_end.is_none() =>
            {
                "mind_unpacking"
            }
            _ if self.underway(r)
                || organization.task.unpack_at.is_some()
                || self.company_moving(r) =>
            {
                "mind_moving"
            }
            _ => match mending {
                Some(Piece::Building(b)) if self.buildings[b].constructing => "mind_building",
                Some(_) => "mind_repairing",
                None => "mind_resting",
            },
        }
    }

    /// What bears on the morale of the organization at `r`: the properties
    /// of its template and those it has for a time, its side's
    /// technologies that are on its kind, its experience level's and its
    /// entrenchment's.
    pub(crate) fn morale_effects(&self, r: usize) -> impl Iterator<Item = &MoraleEffect> {
        let organization = &self.organizations[r];
        let (owner, template) = (organization.owner, &organization.template);
        let table = &self.rules.morale_effects;
        let level = self.level_property(r).and_then(|p| table.get(p));
        let entrenched = organization.entrenched.iter().flatten();
        let on = [crate::targets::Thing::Organization(r)];
        (self.template_effects(owner, template, &organization.properties, &on))
            .chain(level)
            .chain(entrenched.filter_map(|p| table.get(p)))
    }

    /// What a thing of `owner`'s made from `template` holding `held` has for
    /// morale: its template's own properties, then what
    /// [`World::bearing`] gives.
    fn template_effects<'a>(
        &'a self,
        owner: u32,
        template: &Id,
        held: &'a [crate::Held],
        on: &[crate::targets::Thing],
    ) -> impl Iterator<Item = &'a MoraleEffect> + use<'a> {
        let table = &self.rules.morale_effects;
        self.bearing_with_own(table, |e| &e.requires, owner, template, held, on)
    }

    /// What the unit at `u`'s template adds to its organization's morale.
    fn morale_value(&self, u: usize) -> f32 {
        let template = &self.units[u].template;
        self.rules
            .morale_values
            .get(template)
            .copied()
            .unwrap_or(0.0)
    }

    /// The most morale the organization at `r` can have: what every slot
    /// of it adds, filled or not, and the `MORALE` its present members and
    /// it have. Its level's counts for each present member and once more
    /// for it.
    pub(crate) fn maximum_morale(&self, r: usize) -> f32 {
        let organization = &self.organizations[r];
        let slots: f32 = organization
            .units
            .iter()
            .map(|&u| self.morale_value(u))
            .sum();
        if slots <= 0.0 {
            return 0.0;
        }
        let level = self
            .level_property(r)
            .and_then(|p| self.rules.morale_effects.get(p));
        let members: f32 = (self.survivors(r))
            .flat_map(|u| {
                let template = &self.units[u].template;
                let on = self.weighed(crate::Target::Unit(u));
                self.template_effects(organization.owner, template, &[], &on)
                    .chain(level)
            })
            .map(|e| e.morale)
            .sum();
        let own: f32 = self.morale_effects(r).map(|e| e.morale).sum();
        (slots + members + own).max(0.0)
    }

    /// The morale at or below which the organization at `r` routs.
    pub fn breakpoint(&self, r: usize) -> f32 {
        let template = &self.organizations[r].template;
        let own = self.rules.morale_breakpoints.get(template).copied();
        own.unwrap_or(0.0) + self.morale_effects(r).map(|e| e.breakpoint).sum::<f32>()
    }

    /// Works the organization at `r`'s maximum morale out again, its morale
    /// keeping the same share of it, or coming back to full if `refresh`.
    pub(crate) fn refigure_morale(&mut self, r: usize, refresh: bool) {
        let max = self.maximum_morale(r);
        let organization = &mut self.organizations[r];
        let share = match organization.morale_max > 0.0 && !refresh {
            true => organization.morale / organization.morale_max,
            false => 1.0,
        };
        organization.morale_max = max;
        organization.morale = max * share;
    }

    fn berserk(&self, r: usize) -> bool {
        self.morale_effects(r).any(|e| e.berserk)
    }

    /// Whether an enemy organization, or a building firing on it, is
    /// engaging the one at `r`.
    pub(crate) fn engaged_by_enemy(&self, r: usize) -> bool {
        self.engagers(r).next().is_some() || self.building_engaging(r)
    }

    /// The enemy organizations engaging the one at `r`.
    pub(crate) fn engagers(&self, r: usize) -> impl Iterator<Item = usize> + '_ {
        let them = Piece::Organization(r);
        self.remaining_organizations().filter(move |&e| {
            self.organizations[e].engaged.contains(&them) && self.hostile(e, them)
        })
    }

    /// Whether the organization at `r` is in a fight: engaging something,
    /// or engaged by an enemy.
    pub fn fighting(&self, r: usize) -> bool {
        !self.organizations[r].engaged.is_empty() || self.engaged_by_enemy(r)
    }

    /// Takes `amount` of the organization at `r`'s morale for something
    /// that a [`MoraleEffect::berserk`] one shrugs off when `shrugged`, as
    /// fighting, running and weapons are. One unpacked loses none.
    pub(crate) fn lose_morale(&mut self, r: usize, amount: f32, shrugged: bool) {
        let organization = &self.organizations[r];
        if amount <= 0.0
            || organization.morale_max <= 0.0
            || organization.unpacked_into.is_some()
            || shrugged && self.berserk(r)
        {
            return;
        }
        // One with nobody left has no one to break.
        let gone = self.destroyed(r);
        let was = organization.morale;
        let now = (was - amount).max(0.0);
        self.organizations[r].morale = now;
        if gone || self.organizations[r].routing() {
            return;
        }
        let breakpoint = self.breakpoint(r);
        let broken = now > 0.0 && now <= breakpoint && was > breakpoint;
        let spent = now <= 0.0 && was > 0.0 && !self.fighting(r);
        if broken || spent {
            self.rout(r);
        }
    }

    /// Adds `amount` to the organization at `r`'s morale, up to its most.
    pub(crate) fn gain_morale(&mut self, r: usize, amount: f32) {
        let organization = &mut self.organizations[r];
        if amount > 0.0 && organization.morale_max > 0.0 {
            organization.morale = (organization.morale + amount).min(organization.morale_max);
        }
    }

    /// What the organization of the member at `u` loses as it dies, and
    /// what its killer's organization wins for the kill, if a unit killed
    /// it, and for the organization if it was the last of it.
    pub(crate) fn mourn(&mut self, u: usize) {
        self.note_death(Target::Unit(u));
        self.pick_death(u);
        let rules = self.rules.morale_rules;
        let r = self.units[u].organization;
        self.lose_morale(r, self.morale_value(u) * rules.death_factor, false);
        let owner = self.organizations[r].owner;
        if let Some(Target::Unit(k)) = self.killer(self.units[u].struck, owner) {
            let killers = self.units[k].organization;
            let (killer, victim) = (self.unit_value(k), self.unit_value(u));
            self.credit_kill(u, k, [victim, killer]);
            if killer > 0.0 {
                let [low, high] = rules.slayer_factor;
                let factor = ((victim / killer + 1.0) / 2.0).clamp(low, high);
                self.gain_morale(killers, rules.slayer_base * factor);
            }
        }
        if self.destroyed(r) {
            self.credit_destruction(r);
        }
    }

    /// Has the organization at `r` break and run: its owner is told, those
    /// engaging it take heart, and it drops everything to run.
    pub(crate) fn rout(&mut self, r: usize) {
        let owner = self.organizations[r].owner;
        self.notices.push(Notice::Routed {
            player: owner,
            organization: r,
        });
        self.credit_rout(r);
        self.hearten_breakers(r);
        let now = self.time;
        let until = now + self.rules.morale_rules.routing_time;
        let organization = &mut self.organizations[r];
        organization.take_order(Order::Move);
        organization.queue.clear();
        organization.engaged.clear();
        organization.task.bombarding = false;
        organization.mind = Mind::Routing {
            to: None,
            until,
            retry: now,
        };
        for &u in &organization.units {
            let unit = &mut self.units[u];
            unit.target = None;
            unit.closing = None;
            unit.shelling = None;
        }
        self.break_formation(r);
        self.run_away(r);
    }

    /// Gives each organization engaging the one at `r`, which is routing,
    /// the morale breaking it wins: [morale#breaker-gain].
    fn hearten_breakers(&mut self, r: usize) {
        let rules = &self.rules.morale_rules;
        let fleeing = self.organizations[r].morale_max;
        let [low, high] = rules.breaker_factor;
        let base = rules.breaker_base;
        let gains: Vec<(usize, f32)> = (self.engagers(r))
            .filter(|&e| self.organizations[e].morale_max > 0.0)
            .map(|e| {
                let factor = (fleeing / self.organizations[e].morale_max).clamp(low, high);
                (e, base * factor)
            })
            .collect();
        for (e, gain) in gains {
            self.gain_morale(e, gain);
        }
    }

    /// Has each member of the organization at `r` keep where it stands
    /// from its leader, on the map's own axes, while it has no formation.
    pub(crate) fn break_formation(&mut self, r: usize) {
        let [lx, ly] = self.leader_position(r);
        let places = (self.organizations[r].units.iter())
            .map(|&u| {
                let [x, y] = self.units[u].position;
                [x - lx, y - ly]
            })
            .collect();
        self.organizations[r].broken_places = places;
    }

    /// Sends the routing organization at `r` to the best place it finds to
    /// run to, or has it wait to look again if it finds none.
    fn run_away(&mut self, r: usize) {
        let Mind::Routing { until, .. } = self.organizations[r].mind else {
            return;
        };
        let now = self.time;
        match self.rout_point(r) {
            Some(to) => {
                self.organizations[r].mind = Mind::Routing {
                    to: Some(to),
                    until,
                    retry: now,
                };
                self.send_along(r, to);
            }
            None => {
                let retry = now + ROUT_RETRY;
                self.organizations[r].mind = Mind::Routing {
                    to: None,
                    until,
                    retry,
                };
            }
        }
    }

    /// The guard zones of `player`'s enemies, as where each is and how far
    /// it reaches: one round each living enemy thing that sends out units
    /// of its own.
    pub(crate) fn guard_zones(&self, player: u32) -> Vec<([f32; 2], f32)> {
        let zones = &self.rules.guard_zones;
        let units = (self.units.iter()).filter(|unit| unit.alive()).map(|unit| {
            let piece = Piece::Organization(unit.organization);
            (&unit.template, piece, unit.position)
        });
        let buildings = (self.buildings.iter().enumerate())
            .filter(|(_, building)| building.standing())
            .map(|(b, building)| (&building.template, Piece::Building(b), building.position));
        (units.chain(buildings))
            .filter_map(|(template, piece, at)| {
                let range = *zones.get(template)?;
                let owner = self.piece_owner(piece);
                let enemy = self.sides.relation(player, owner) == crate::Relation::Enemy;
                enemy.then_some((at, range))
            })
            .collect()
    }

    /// The best place for the organization at `r` to run to, of those it
    /// can reach that it tries: away from those engaging it and toward its
    /// side's supply.
    fn rout_point(&mut self, r: usize) -> Option<[f32; 2]> {
        let rules = self.rules.morale_rules.rout;
        let here = self.centre(r);
        let reach = self.organizations[r].control(&self.rules.guard_rules);
        let from = self.fleeing(r, here);
        let mut ways: Vec<f32> = (0..rules.random_candidates)
            .map(|_| self.chance() * TAU)
            .collect();
        let swing = rules.supply_zone_max_angle_delta.to_radians();
        for &b in &from.providers {
            let toward = bearing(displacement(here, self.buildings[b].position));
            ways.extend(
                (0..rules.supply_zone_candidates)
                    .map(|_| toward + (self.chance() * 2.0 - 1.0) * swing),
            );
        }
        let size = self.pathing.size();
        let points: Vec<([f32; 2], f32)> = (ways.into_iter())
            .map(|way| {
                let length = reach + self.chance() * rules.max_distance_delta;
                let (sin, cos) = libm::sincosf(way);
                let length = edge_cut(here, [cos, sin], length, size);
                // Kept a tile in, so the edge's own tiles count as on the map.
                let point = self
                    .pathing
                    .inside([here[0] + cos * length, here[1] + sin * length]);
                let fuzz = self.chance() * rules.scoring.fuzziness;
                (point, fuzz)
            })
            .collect();
        let domain = self.leader_domain(r);
        points
            .into_iter()
            .filter(|&(point, _)| path::reaches(&self.pathing, domain, here, point))
            .map(|(point, fuzz)| (point, self.place_score(&rules.scoring, &from, point) + fuzz))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(point, _)| point)
    }

    /// What the organization at `r` runs from, as it stands at `here`.
    pub(crate) fn fleeing(&self, r: usize, here: [f32; 2]) -> Fleeing {
        let owner = self.organizations[r].owner;
        Fleeing {
            here,
            owner,
            engagers: self.engagers(r).collect(),
            enemies: (self.remaining_organizations())
                .filter(|&e| self.hostile(r, Piece::Organization(e)))
                .collect(),
            guarded: self.guard_zones(owner),
            providers: (0..self.buildings.len())
                .filter(|&b| {
                    let building = &self.buildings[b];
                    building.supply.zone.is_some() && self.shares_supply(owner, building.owner)
                })
                .collect(),
        }
    }

    /// How good `point` is, by `rules`, for an organization leaving as
    /// `from` has it to go to, before its fuzz: [morale#rout-destination],
    /// and [computer-players#recover-place] with the `Recover` settings.
    pub(crate) fn place_score(&self, rules: &PlaceScoring, from: &Fleeing, point: [f32; 2]) -> f32 {
        let here = from.here;
        let mut score = rules.base_value;
        if !from.engagers.is_empty() {
            let each = from.engagers.iter().map(|&e| {
                let there = self.centre(e);
                let angle = angle_between(displacement(here, there), displacement(here, point));
                let off = distance(there, point).min(rules.factor_enemy_dist_cap);
                angle * rules.factor_enemy_angle + off * rules.factor_enemy_dist
            });
            score += each.sum::<f32>() / from.engagers.len() as f32;
        }
        let moved = distance(here, point).min(rules.factor_moved_dist_cap);
        score -= moved * rules.factor_moved_dist;
        let controlled = from.enemies.iter().any(|&e| {
            let reach = self.organizations[e].control(&self.rules.guard_rules);
            within_strictly(self.centre(e), point, reach)
        });
        if controlled {
            score -= rules.penalty_enemy_zoc;
        }
        if (from.guarded.iter()).any(|&(at, range)| within_strictly(at, point, range)) {
            score -= rules.penalty_enemy_zog;
        }
        if self.supplied(from.owner, point) {
            score += rules.bonus_friendly_zos;
        }
        let reaching = from
            .providers
            .iter()
            .filter(|&&b| (self.buildings[b].supply.zone.as_ref()).is_some_and(|z| z.holds(point)));
        score += rules.bonus_supply_in_range * reaching.count() as f32;
        let nearest = (from.providers.iter())
            .map(|&b| distance(self.buildings[b].position, point))
            .min_by(f32::total_cmp);
        if let Some(d) = nearest {
            score -= d.min(rules.factor_supply_dist_cap) * rules.factor_supply_dist;
        }
        score
    }

    /// What the organization at `r`'s leader moves over, or its first
    /// surviving member's.
    fn leader_domain(&self, r: usize) -> tgmap::Domain {
        self.units[self.leading(r)].domain
    }

    /// The unit at the organization at `r`'s head: its leader, or its
    /// first surviving member.
    pub(crate) fn leading(&self, r: usize) -> usize {
        let organization = &self.organizations[r];
        let leader = organization.leader_unit();
        leader
            .filter(|&u| self.units[u].alive())
            .or_else(|| self.survivors(r).next())
            .unwrap_or(organization.units[0])
    }

    /// Plays a tick of morale: routs running their course, and on each
    /// organization's beat, what fighting takes and resting gives back.
    pub(crate) fn keep_morale(&mut self) {
        for r in 0..self.organizations.len() {
            if self.organizations[r].morale_max <= 0.0 || self.destroyed(r) {
                continue;
            }
            self.carry_on(r);
            if self.on_beat(r) {
                self.morale_beat(r);
            }
        }
    }

    /// Moves the organization at `r` on through a rout or a reform.
    fn carry_on(&mut self, r: usize) {
        let now = self.time;
        match self.organizations[r].mind {
            Mind::Routing { to, until, retry } => {
                let arrived = to.is_some() && !self.underway(r);
                if arrived || now >= until {
                    self.end_rout(r, arrived);
                } else if to.is_none() && now >= retry {
                    self.run_away(r);
                }
            }
            Mind::Reforming { until } => {
                let organization = &self.organizations[r];
                let leader = organization.leader_unit();
                let leaderless = leader.is_some_and(|u| !self.units[u].alive());
                let engaged = !organization.engaged.is_empty();
                if now >= until || !self.underway(r) || leaderless || engaged {
                    self.organizations[r].mind = Mind::Steady;
                }
            }
            Mind::Exhausted if self.organizations[r].morale > self.breakpoint(r) => {
                self.organizations[r].mind = Mind::Steady;
            }
            _ => {}
        }
        let organization = &self.organizations[r];
        let there = !organization.travelling && organization.task.resume.is_none();
        if there && self.at_rest(r) {
            self.organizations[r].rested_in = self.organizations[r].formation;
        }
    }

    /// Ends the organization at `r`'s rout: out of morale it's exhausted,
    /// otherwise it reforms where it ran to, or, out of time short of it,
    /// simply stops routing.
    fn end_rout(&mut self, r: usize, arrived: bool) {
        let now = self.time;
        let reform = self.rules.morale_rules.reform_time;
        if self.organizations[r].morale <= 0.0 {
            self.organizations[r].mind = Mind::Exhausted;
            self.rest_exhausted(r);
            return;
        }
        self.organizations[r].mind = match arrived {
            true => {
                self.take_places(r);
                Mind::Reforming {
                    until: now + reform,
                }
            }
            false => {
                self.stand_still(r);
                Mind::Steady
            }
        };
    }

    /// Has the Exhausted organization at `r`, its rout or fight over, stop
    /// where it is, its members going to their places only if its chosen
    /// formation isn't the one it last rested in
    /// ([morale#exhausted-stops]).
    ///
    /// [morale#exhausted-stops]: ../../../docs/spec/morale.toml
    pub(crate) fn rest_exhausted(&mut self, r: usize) {
        self.stand_still(r);
        self.organizations[r].resend_places = false;
        for u in self.survivors(r).collect::<Vec<_>>() {
            self.units[u].closing = None;
        }
        if self.organizations[r].formation != self.organizations[r].rested_in {
            self.take_places(r);
        }
    }

    /// Has the organization at `r` give up the way it was going and stand
    /// where it is.
    fn stand_still(&mut self, r: usize) {
        self.drop_route(r);
        self.organizations[r].position = self.standing_point(r);
        self.organizations[r].travelling = false;
        for u in self.survivors(r).collect::<Vec<_>>() {
            self.units[u].halt();
        }
    }

    /// A second of the organization at `r`'s morale: lost to being fought,
    /// regained resting, and broken again where it's still low.
    fn morale_beat(&mut self, r: usize) {
        let rules = self.rules.morale_rules;
        let engaged = self.engaged_by_enemy(r);
        if engaged && self.organizations[r].engaged_before {
            let organization = &self.organizations[r];
            let slots = organization.units.len().max(1) as f32;
            let empty = slots - self.survivors(r).count() as f32;
            let factor = 1.0 + (rules.engagement_loss_factor_max - 1.0) * empty / slots;
            let rate = 1.0 + self.morale_effects(r).map(|e| e.loss_rate).sum::<f32>();
            let loss = rules.engagement_loss * factor / rate.max(f32::EPSILON);
            self.lose_morale(r, loss, true);
        }
        self.organizations[r].engaged_before = engaged;
        if self.regaining(r) {
            let recovery = 1.0 + self.morale_effects(r).map(|e| e.recovery_rate).sum::<f32>();
            let gain = (rules.replenish + self.morale_bonus(r)) * recovery;
            self.gain_morale(r, gain);
        }
        let organization = &self.organizations[r];
        if organization.unpacked_into.is_some() || organization.routing() {
            return;
        }
        let morale = organization.morale;
        let low = morale > 0.0 && morale <= self.breakpoint(r) && self.fighting(r);
        if low || (morale <= 0.0 && self.idle(r)) {
            self.rout(r);
        }
    }

    /// Whether the organization at `r` is doing something the data has it
    /// regain morale doing, and never while it's in a fight or landing.
    fn regaining(&self, r: usize) -> bool {
        let organization = &self.organizations[r];
        let away = organization.arriving || organization.unpacked_into.is_some();
        if away || self.fighting(r) {
            return false;
        }
        self.conduct(self.activity(r)).morale_replenish
    }

    /// Whether the organization at `r` takes orders that move or fight it:
    /// none while it routs, is exhausted or is out of morale.
    pub(crate) fn may_steer(&self, r: usize) -> Result<(), Refused> {
        let Some(organization) = self.organizations.get(r) else {
            return Ok(());
        };
        match organization.mind {
            Mind::Routing { .. } => Err(Refused::Routing),
            Mind::Exhausted => Err(Refused::Exhausted),
            _ if organization.spent() => Err(Refused::Exhausted),
            _ => Ok(()),
        }
    }

    /// Ends a reform that an order to the organization at `r` cuts short.
    pub(crate) fn settle(&mut self, r: usize) {
        if let Some(organization) = self.organizations.get_mut(r)
            && matches!(organization.mind, Mind::Reforming { .. })
        {
            organization.mind = Mind::Steady;
        }
    }

    /// Whether `player` may order the organization at `r` to run: not while
    /// it's in a fight of its own with its morale too low. Being shot at
    /// while doing something else isn't one.
    pub(crate) fn may_run(&self, player: u32, r: usize) -> Result<(), Refused> {
        self.may_command(player, r)?;
        let organization = &self.organizations[r];
        let penalty = self.rules.morale_rules.retreat_penalty;
        let low = organization.morale < self.breakpoint(r) + penalty + 1.0;
        if self.lone(r) {
            // Run is a regiment's alone (`commands#lone-unit-commands`).
            return Err(Refused::Unable);
        }
        let engaging = !organization.engaged.is_empty();
        match organization.morale_max > 0.0 && low && engaging {
            true => Err(Refused::Unable),
            false => Ok(()),
        }
    }

    /// What running costs the organization at `r`, if it's engaged: only
    /// being shot at while doing something else costs nothing.
    pub(crate) fn flee(&mut self, r: usize) {
        let organization = &self.organizations[r];
        if organization.morale_max > 0.0 && !organization.engaged.is_empty() {
            let penalty = self.rules.morale_rules.retreat_penalty;
            self.lose_morale(r, penalty, true);
        }
    }

    /// Whether `player` may order the organization at `r` to rout: only
    /// one with morale that's engaging enemies and can move.
    pub(crate) fn may_rout(&self, player: u32, r: usize) -> Result<(), Refused> {
        self.may_command(player, r)?;
        self.may_steer(r)?;
        let organization = &self.organizations[r];
        let moves = organization.speed > 0.0 && organization.unpacked_into.is_none();
        let engaging = !organization.engaged.is_empty();
        match organization.morale_max > 0.0 && moves && engaging && !self.lone(r) {
            true => Ok(()),
            false => Err(Refused::Unable),
        }
    }
}

/// What an organization weighs places to rout or recover to by, gathered
/// once for all of them.
pub(crate) struct Fleeing {
    /// Where it leaves from.
    here: [f32; 2],
    owner: u32,
    /// The organizations engaging it.
    engagers: Vec<usize>,
    /// The organizations hostile to it.
    enemies: Vec<usize>,
    /// Its enemies' guard zones, as where each is and how far it reaches.
    guarded: Vec<([f32; 2], f32)>,
    /// The buildings of its side or an ally's laying supply zones.
    providers: Vec<usize>,
}

/// How far from `from` along the unit vector `way` a point `length` away
/// can be before it leaves a map `size` across.
fn edge_cut(from: [f32; 2], way: [f32; 2], length: f32, size: f32) -> f32 {
    let mut most = length;
    for i in 0..2 {
        let limit = match way[i] {
            w if w > 0.0 => (size - from[i]) / w,
            w if w < 0.0 => -from[i] / w,
            _ => continue,
        };
        most = most.min(limit.max(0.0));
    }
    most
}

/// The angle between two directions, in degrees from 0 to 180; 0 where
/// either is none.
fn angle_between(a: [f32; 2], b: [f32; 2]) -> f32 {
    match (normalised(a), normalised(b)) {
        (Some(a), Some(b)) => {
            let cos = dot(a, b).clamp(-1.0, 1.0);
            libm::acosf(cos).to_degrees()
        }
        _ => 0.0,
    }
}

crate::hash::digest_enum!(Mind { Steady, Routing { to, until, retry }, Reforming { until }, Exhausted });

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::*;

    use crate::{Command, Refused};

    /// Gives every unit in `w` a morale value of `value` and every
    /// organization a breakpoint of `breakpoint`, starting them at full.
    fn with_morale(mut w: World, value: f32, breakpoint: f32) -> World {
        for u in &w.units {
            w.rules.morale_values.insert(u.template.clone(), value);
        }
        for r in &w.organizations {
            w.rules
                .morale_breakpoints
                .insert(r.template.clone(), breakpoint);
        }
        for r in 0..w.organizations.len() {
            w.refigure_morale(r, true);
        }
        w
    }

    /// Player 1's and player 2's riflemen 10 apart, in each other's range
    /// and too weak to kill each other for a long while, worth 50 morale
    /// each with a breakpoint of 20.
    fn standoff() -> World {
        let w = battle(
            &[1, 2],
            vec![
                soldier(vec![rifle(12.0, 0.1)]),
                soldier(vec![rifle(12.0, 0.1)]),
            ],
            at_war(),
        );
        with_morale(w, 50.0, 20.0)
    }

    fn effect(f: impl FnOnce(&mut MoraleEffect)) -> MoraleEffect {
        let mut e = MoraleEffect::default();
        f(&mut e);
        e
    }

    /// Plays `w` until each side's rifleman engages the other.
    fn engaged(w: &mut World) {
        for _ in 0..50 {
            if w.engaged_by_enemy(0) && w.engaged_by_enemy(1) {
                return;
            }
            w.tick();
        }
        panic!("never engaged");
    }

    #[test]
    fn maximum_morale_counts_every_slot_and_the_bonuses() {
        let mut w = world(tgmap::Pathing::uniform(40, tgmap::Domain::Land));
        w.rules.morale_values.insert("soldier".into(), 5.0);
        w.rules.morale_breakpoints.insert("squad".into(), 4.0);
        w.rules.kinds.insert("squad".into(), kind(&["brave"]));
        let brave = effect(|e| {
            e.morale = 2.0;
            e.breakpoint = 1.0;
        });
        w.rules.morale_effects.insert("brave".into(), brave);
        w.refigure_morale(0, true);
        assert_eq!(w.organizations[0].morale_max, 12.0);
        assert_eq!(w.organizations[0].morale, 12.0);
        assert_eq!(w.breakpoint(0), 5.0);
        // A lost member's slot still counts, and the share is kept.
        w.organizations[0].morale = 6.0;
        w.units[1].died = Some(0.0);
        w.rules.morale_effects.clear();
        w.refigure_morale(0, false);
        assert_eq!(w.organizations[0].morale_max, 10.0);
        assert_eq!(w.organizations[0].morale, 5.0);
        // Without morale values it has no morale to lose.
        w.rules.morale_values.clear();
        w.refigure_morale(0, true);
        w.lose_morale(0, 1.0, false);
        assert_eq!(w.organizations[0].morale, 0.0);
        assert_eq!(w.organizations[0].mind, Mind::Steady);
    }

    #[test]
    fn being_engaged_wears_morale_down_each_second() {
        let mut w = standoff();
        engaged(&mut w);
        run(&mut w, 1.5);
        let before = w.organizations[0].morale;
        run(&mut w, 4.0);
        let lost = before - w.organizations[0].morale;
        assert!((lost - 2.0).abs() < 1e-3, "{lost}");
        // Half again on its loss rate loses a third less.
        let steady = effect(|e| e.loss_rate = 0.5);
        w.rules.morale_effects.insert("dug_in".into(), steady);
        w.give(Piece::Organization(0), "dug_in".into(), 100.0);
        let before = w.organizations[0].morale;
        run(&mut w, 3.0);
        let lost = before - w.organizations[0].morale;
        assert!((lost - 1.0).abs() < 1e-3, "{lost}");
    }

    #[test]
    fn empty_slots_make_a_fight_cost_more() {
        let mut w = standoff();
        // A second, lost, slot in the first organization.
        let mut lost = w.units[0].clone();
        lost.died = Some(0.0);
        w.units.push(lost);
        let u = w.units.len() - 1;
        w.organizations[0].units.push(u);
        w.refigure_morale(0, true);
        engaged(&mut w);
        run(&mut w, 1.5);
        let before = w.organizations[0].morale;
        run(&mut w, 2.0);
        // 0.5 × (1 + (3 − 1) × ½) a second.
        let lost = before - w.organizations[0].morale;
        assert!((lost - 2.0).abs() < 1e-3, "{lost}");
    }

    #[test]
    fn deaths_cost_their_organization_and_kills_win_by_combat_value() {
        let mut w = standoff();
        w.organizations[0].morale = 30.0;
        rate(&mut w, "soldier", 10.0);
        hit_by(&mut w, 1, 0);
        w.mourn(1);
        // A quarter of the victim's value lost, and for killing an equal
        // 0.5 × (1 + 1) ÷ 2 won.
        assert_eq!(w.organizations[1].morale, 50.0 - 12.5);
        assert_eq!(w.organizations[0].morale, 30.5);
        // A stronger killer wins less.
        rate(&mut w, "strong", 100.0);
        w.units[0].template = "strong".into();
        let ratio = w.unit_value(1) / w.unit_value(0);
        assert!(ratio < 0.5);
        hit_by(&mut w, 1, 0);
        w.mourn(1);
        let morale = 30.5 + 0.5 * (ratio + 1.0) / 2.0;
        assert!((w.organizations[0].morale - morale).abs() < 1e-4);
        // One worth nothing wins nothing.
        w.rules.combat_profiles.clear();
        hit_by(&mut w, 1, 0);
        w.mourn(1);
        assert!((w.organizations[0].morale - morale).abs() < 1e-4);
        // A shot that kills does the same.
        let mut w = standoff();
        w.units[1].health = 0.05;
        run(&mut w, 1.0);
        assert!(!w.units[1].alive());
        assert!(w.organizations[1].morale <= 50.0 - 12.5);
    }

    #[test]
    fn weapons_with_morale_loss_take_it_from_each_unit_they_hit() {
        let mut w = standoff();
        (w.units[1].fighter_mut().weapons[0].hits).push(tgdata::WeaponHit {
            targets: Default::default(),
            on_user: false,
            does: tgdata::Does::Morale(0.75),
        });
        w.organizations[0].morale_max = 50.0;
        w.organizations[0].morale = 50.0;
        // A shot or two before the fight's own wear starts.
        for _ in 0..3 {
            w.tick();
        }
        let hit = w.units[0].health < 100.0;
        assert!(hit);
        assert_eq!(w.organizations[0].morale, 50.0 - 0.75);
        // Berserk shrugs it off, though not deaths.
        let berserk = effect(|e| e.berserk = true);
        w.rules.morale_effects.insert("berserk".into(), berserk);
        w.give(Piece::Organization(0), "berserk".into(), 100.0);
        w.lose_morale(0, 3.0, true);
        assert_eq!(w.organizations[0].morale, 50.0 - 0.75);
        w.mourn(0);
        assert_eq!(w.organizations[0].morale, 50.0 - 0.75 - 12.5);
    }

    #[test]
    fn resting_regains_morale_and_supply_adds_to_it() {
        let mut w = with_morale(supplied_division(), 5.0, 2.0);
        let r = 1;
        w.organizations[r].morale = 1.0;
        w.organizations[r].mind = Mind::Exhausted;
        let in_supply = w.organizations[r].in_supply;
        assert!(in_supply);
        run(&mut w, 1.0);
        let rate = w.rules.morale_rules.replenish + w.rules.supply_rules.morale_bonus;
        assert!((w.organizations[r].morale - (1.0 + rate)).abs() < 1e-3);
        // Back above its breakpoint, it takes orders again.
        w.tick();
        assert_eq!(w.organizations[r].mind, Mind::Steady);
        // Recovery rates multiply it.
        let rallied = effect(|e| e.recovery_rate = 1.0);
        w.rules.morale_effects.insert("rallied".into(), rallied);
        w.give(Piece::Organization(r), "rallied".into(), 100.0);
        let before = w.organizations[r].morale;
        run(&mut w, 1.0);
        let gained = w.organizations[r].morale - before;
        assert!((gained - 2.0 * rate).abs() < 1e-3, "{gained}");
    }

    #[test]
    fn morale_falling_to_the_breakpoint_routs_away_from_the_enemy() {
        let mut w = standoff();
        engaged(&mut w);
        w.organizations[0].morale = 20.2;
        w.organizations[1].morale = 40.0;
        w.take_notices();
        let start = distance(w.centre(0), w.centre(1));
        run(&mut w, 1.0);
        assert!(w.organizations[0].routing());
        assert!(w.organizations[0].engaged.is_empty());
        let routed = Notice::Routed {
            player: 1,
            organization: 0,
        };
        assert!(w.notices().contains(&routed));
        // Its enemy took heart: 3 × (50 ÷ 50).
        assert!(
            w.organizations[1].morale >= 43.0 - 0.5,
            "{}",
            w.organizations[1].morale
        );
        let to = [30.0, 30.0];
        let order = Command::Move {
            organization: 0,
            to,
            facing: None,
        };
        assert_eq!(w.apply(1, order.clone()), Err(Refused::Routing));
        run(&mut w, 3.0);
        assert!(distance(w.centre(0), w.centre(1)) > start);
        // It doesn't take the enemy on as it goes.
        assert!(w.organizations[0].engaged.is_empty());
    }

    #[test]
    fn a_rout_that_gets_there_reforms_harmlessly_then_is_itself_again() {
        let mut w = standoff();
        w.rules.morale_rules.routing_time = 30.0;
        engaged(&mut w);
        w.organizations[0].morale = 20.2;
        run(&mut w, 1.0);
        assert!(w.organizations[0].routing());
        // Its enemy gone, nothing wears it down as it goes.
        w.destroy(1);
        let mut reformed = false;
        for _ in 0..300 {
            w.tick();
            if let Mind::Reforming { .. } = w.organizations[0].mind {
                reformed = true;
                break;
            }
        }
        assert!(reformed);
        assert!(matches!(w.organizations[0].mind, Mind::Reforming { .. }));
        // It takes orders, and regains morale.
        let before = w.organizations[0].morale;
        run(&mut w, 2.0);
        assert!(w.organizations[0].morale > before);
        let reform = w.rules.morale_rules.reform_time;
        run(&mut w, reform);
        assert_eq!(w.organizations[0].mind, Mind::Steady);
    }

    #[test]
    fn a_rout_out_of_time_simply_stops() {
        let mut w = standoff();
        w.rules.morale_rules.routing_time = 0.5;
        engaged(&mut w);
        w.organizations[0].morale = 20.2;
        run(&mut w, 1.6);
        let mind = w.organizations[0].mind;
        assert!(!w.organizations[0].routing(), "{mind:?}");
        assert!(!matches!(mind, Mind::Reforming { .. }), "{mind:?}");
    }

    #[test]
    fn spent_regiments_are_exhausted_after_their_rout_and_take_no_orders() {
        let mut w = standoff();
        // Neither takes on the other.
        for r in &mut w.organizations {
            r.formations[0].aggressive = false;
        }
        w.organizations[0].morale = 1.0;
        // Out of a fight, it routs as it falls to 0.
        w.lose_morale(0, 5.0, false);
        assert!(w.organizations[0].routing());
        let routing = w.rules.morale_rules.routing_time;
        run(&mut w, routing + 1.0);
        assert_eq!(w.organizations[0].mind, Mind::Exhausted);
        assert!(!w.underway(0));
        let order = Command::Stop { organization: 0 };
        assert_eq!(w.apply(1, order), Err(Refused::Exhausted));
        // Disbanding is an order too; joining an HQ isn't held up by it.
        let order = Command::Disband { organization: 0 };
        assert_eq!(w.check(1, &order), Err(Refused::Exhausted));
    }

    #[test]
    fn falling_straight_to_nothing_mid_fight_waits_till_the_fight_ends() {
        let mut w = standoff();
        engaged(&mut w);
        w.lose_morale(0, 100.0, false);
        assert_eq!(w.organizations[0].morale, 0.0);
        assert!(!w.organizations[0].routing());
    }

    #[test]
    fn low_morale_withdraws_running_and_routing_is_an_order_in_a_fight() {
        let mut w = standoff();
        let rout = Command::Rout { organization: 0 };
        assert_eq!(w.check(1, &rout), Err(Refused::Unable));
        engaged(&mut w);
        w.organizations[0].morale = 20.5;
        let run_off = Command::Run {
            organization: 0,
            to: [10.0, 0.0],
            facing: None,
        };
        assert_eq!(w.check(1, &run_off), Err(Refused::Unable));
        w.organizations[0].morale = 21.0;
        assert_eq!(w.check(1, &run_off), Ok(()));
        let enemy = w.organizations[1].morale;
        w.organizations[1].morale_max = 100.0;
        w.apply(1, rout).unwrap();
        assert!(w.organizations[0].routing());
        // Its enemy won 3 × (50 ÷ 100).
        assert!((w.organizations[1].morale - (enemy + 1.5)).abs() < 1e-3);
    }

    #[test]
    fn a_run_or_attack_on_the_ground_done_with_shows_as_resting() {
        for run_off in [true, false] {
            let mut w = battle(&[1], vec![soldier(Vec::new())], at_war());
            let (organization, to, facing) = (0, [14.0, 10.0], None);
            let order = match run_off {
                true => Command::Run {
                    organization,
                    to,
                    facing,
                },
                false => Command::Attack { organization, to },
            };
            w.apply(1, order).unwrap();
            assert_ne!(w.activity(0), "mind_resting");
            run_until(&mut w, 20.0, |w| w.activity(0) == "mind_resting");
            assert_eq!(w.activity(0), "mind_resting");
        }
    }

    #[test]
    fn running_costs_morale_only_while_engaged() {
        let mut w = standoff();
        w.rules.morale_rules.retreat_penalty = 5.0;
        let run_off = Command::Run {
            organization: 0,
            to: [10.0, 0.0],
            facing: None,
        };
        // Engaged by the enemy without engaging back.
        w.organizations[1].engaged.push(Piece::Organization(0));
        w.apply(1, run_off.clone()).unwrap();
        assert_eq!(w.organizations[0].morale, 50.0);
        engage(&mut w, 0, vec![Piece::Organization(1)]);
        w.apply(1, run_off).unwrap();
        assert_eq!(w.organizations[0].morale, 45.0);
    }

    #[test]
    fn running_gives_those_engaging_it_no_morale() {
        let mut w = standoff();
        engaged(&mut w);
        w.organizations[1].morale_max = 100.0;
        let enemy = w.organizations[1].morale;
        let run_off = Command::Run {
            organization: 0,
            to: [10.0, 0.0],
            facing: None,
        };
        w.apply(1, run_off).unwrap();
        assert_eq!(w.organizations[1].morale, enemy);
    }

    #[test]
    fn unpacked_organizations_lose_no_morale() {
        let mut w = standoff();
        w.organizations[0].unpacked_into = Some(0);
        w.lose_morale(0, 3.0, false);
        assert_eq!(w.organizations[0].morale, 50.0);
    }

    #[test]
    fn regiments_a_map_places_keep_the_share_of_morale_it_stored() {
        let mut w = standoff();
        let mut placed = raised_company(&mut w, 1);
        placed.morale = 0.5;
        w.rules.morale_values.insert("soldier".into(), 10.0);
        let r = w.add_organization(&placed);
        let organization = &w.organizations[r];
        assert!(organization.morale_max > 0.0);
        assert_eq!(organization.morale, organization.morale_max / 2.0);
    }

    #[test]
    fn out_of_morale_regiments_choose_formations_but_take_no_orders_that_move_them() {
        let mut w = standoff();
        w.organizations[0].mind = Mind::Exhausted;
        let formation = Command::Formation {
            organization: 0,
            formation: 0,
        };
        assert_eq!(w.check(1, &formation), Ok(()));
        // Even standing steady, with no morale it takes none.
        w.organizations[0].mind = Mind::Steady;
        w.organizations[0].morale = 0.0;
        let order = Command::Move {
            organization: 0,
            to: [20.0, 20.0],
            facing: None,
        };
        assert_eq!(w.check(1, &order), Err(Refused::Exhausted));
    }

    #[test]
    fn routing_units_hold_their_fire() {
        let mut w = standoff();
        engaged(&mut w);
        w.organizations[0].morale = 20.2;
        run(&mut w, 1.0);
        assert!(w.organizations[0].routing());
        let health = w.units[1].health;
        run(&mut w, 3.0);
        assert_eq!(w.units[1].health, health);
        assert_eq!(w.units[0].target, None);
    }

    #[test]
    fn an_order_or_standing_still_ends_a_reform() {
        let mut w = standoff();
        w.organizations[0].mind = Mind::Reforming { until: 1000.0 };
        // Nowhere to go, it's done at once.
        w.tick();
        assert_eq!(w.organizations[0].mind, Mind::Steady);
        w.organizations[0].mind = Mind::Reforming { until: 1000.0 };
        let order = Command::Move {
            organization: 0,
            to: [20.0, 5.0],
            facing: None,
        };
        w.apply(1, order).unwrap();
        assert_eq!(w.organizations[0].mind, Mind::Steady);
    }

    #[test]
    fn exhausted_regiments_fight_and_rout_if_their_morale_comes_back_low() {
        let mut w = standoff();
        engaged(&mut w);
        w.organizations[0].mind = Mind::Exhausted;
        w.organizations[0].morale = 10.0;
        run(&mut w, 1.0);
        assert!(w.organizations[0].routing());
    }

    #[test]
    fn only_a_regiment_engaging_enemies_may_be_ordered_to_rout() {
        let mut w = standoff();
        engaged(&mut w);
        // Shot at while it engages nothing itself.
        w.organizations[0].engaged.clear();
        assert!(w.fighting(0));
        let rout = Command::Rout { organization: 0 };
        assert_eq!(w.check(1, &rout), Err(Refused::Unable));
    }

    #[test]
    fn exhausted_regiments_regain_no_morale_while_fighting() {
        let mut w = standoff();
        engaged(&mut w);
        w.organizations[0].mind = Mind::Exhausted;
        w.organizations[0].morale = 0.0;
        run(&mut w, 3.0);
        // It fights on at 0 rather than climbing back and routing.
        assert_eq!(w.organizations[0].morale, 0.0);
        assert_eq!(w.organizations[0].mind, Mind::Exhausted);
    }

    #[test]
    fn what_regains_morale_is_what_the_data_says_does() {
        let mut w = standoff();
        assert!(w.regaining(0));
        w.rules.conducts.remove(&Id::from("mind_resting"));
        assert!(!w.regaining(0));
        w.organizations[0].mind = Mind::Reforming { until: 100.0 };
        assert!(w.regaining(0));
    }

    #[test]
    fn an_exhausted_regiment_regains_morale_while_its_members_walk_to_their_places() {
        let mut w = battle(&[1], vec![soldier(Vec::new())], at_war());
        move_to(&mut w, 1, 0, [10.0, 0.0]);
        run(&mut w, 0.5);
        assert!(w.underway(0) && !w.regaining(0));
        w.organizations[0].mind = Mind::Exhausted;
        assert!(w.regaining(0));
    }

    #[test]
    fn building_repairing_or_landing_regains_no_morale() {
        let mut w = with_morale(supplied_division(), 5.0, 2.0);
        let r = 1;
        assert!(w.regaining(r));
        w.organizations[r].task.mending = Some(Piece::Building(0));
        assert!(!w.regaining(r));
        // Nor while some of it is still landing.
        w.organizations[r].task.mending = None;
        w.organizations[r].arriving = true;
        assert!(!w.regaining(r));
    }

    #[test]
    fn run_is_withdrawn_only_in_a_fight_of_its_own() {
        let mut w = standoff();
        engaged(&mut w);
        w.organizations[0].morale = 20.5;
        let run_off = Command::Run {
            organization: 0,
            to: [10.0, 0.0],
            facing: None,
        };
        assert_eq!(w.check(1, &run_off), Err(Refused::Unable));
        // Merely shot at, it may run.
        w.organizations[0].engaged.clear();
        assert!(w.fighting(0));
        assert_eq!(w.check(1, &run_off), Ok(()));
    }

    #[test]
    fn regiments_out_of_morale_show_exhausted_and_control_less() {
        let mut w = standoff();
        w.organizations[0].control_range = 20.0;
        assert_eq!(w.spent_state(0), None);
        engaged(&mut w);
        // Fallen to 0 mid-fight, it's steady but Exhausted.
        w.lose_morale(0, 100.0, false);
        assert_eq!(w.organizations[0].mind, Mind::Steady);
        assert_eq!(w.spent_state(0), Some(tgdata::EXHAUSTED));
        let rules = w.rules.guard_rules;
        assert_eq!(w.organizations[0].control(&rules), 15.0);
        // Routing at 0 too.
        w.rout(0);
        assert_eq!(w.state(0), Some(tgdata::ROUTING));
        assert_eq!(w.spent_state(0), Some(tgdata::EXHAUSTED));
        // Once Exhausted, it's resting too, whatever morale it regains.
        w.stand_still(0);
        (w.organizations[0].mind, w.organizations[0].morale) = (Mind::Exhausted, 1.0);
        w.organizations[1].engaged.clear();
        assert_eq!(w.state(0), Some(tgdata::RESTING));
        assert_eq!(w.spent_state(0), Some(tgdata::EXHAUSTED));
        assert_eq!(w.organizations[0].control(&rules), 15.0);
        // Fighting, it isn't resting.
        w.organizations[0].engaged.push(Piece::Organization(1));
        assert_eq!(w.state(0), None);
        assert_eq!(w.spent_state(0), Some(tgdata::EXHAUSTED));
    }

    /// A regiment with two formations and a second man out of his place in
    /// either, at rest in the first.
    fn straggling() -> World {
        let mut w = battle(&[1], vec![soldier(Vec::new())], at_war());
        let mut second = w.units[0].clone();
        second.position = [w.units[0].position[0] + 6.0, w.units[0].position[1]];
        w.units.push(second);
        let o = &mut w.organizations[0];
        o.units.push(1);
        o.formations[0].offsets = vec![[0.0, 0.0], [2.0, 0.0]];
        let mut other = o.formations[0].clone();
        (other.id, other.offsets) = ("other".into(), vec![[0.0, 0.0], [-2.0, 0.0]]);
        o.formations.push(other);
        (o.combat, o.morale_max, o.morale) = (None, 100.0, 0.0);
        w
    }

    #[test]
    fn units_exhausted_stop_where_they_are_unless_another_formation_was_chosen() {
        for chosen in [0, 1] {
            let mut w = straggling();
            w.rout(0);
            let last = w.organizations[0].formations.len() - 1;
            let formation = if chosen == 0 { 0 } else { last };
            w.set_formation(1, 0, formation).unwrap();
            w.end_rout(0, true);
            assert_eq!(w.organizations[0].mind, Mind::Exhausted);
            assert_eq!(w.units[1].moving(), chosen == 1);
            // The same once a fight is over.
            let mut w = straggling();
            w.organizations[0].mind = Mind::Exhausted;
            w.organizations[0].formation = formation;
            w.rest_exhausted(0);
            assert_eq!(w.units[1].moving(), chosen == 1);
            // Nor does a look at its places left from before send them.
            let mut w = straggling();
            w.organizations[0].mind = Mind::Exhausted;
            (
                w.organizations[0].formation,
                w.organizations[0].resend_places,
            ) = (formation, true);
            w.rest_exhausted(0);
            let at = w.units[1].position;
            run(&mut w, 3.0);
            assert_eq!(w.units[1].position != at, chosen == 1);
        }
    }

    #[test]
    fn a_formation_an_exhausted_regiment_has_rested_in_is_the_one_it_keeps() {
        let mut w = straggling();
        w.organizations[0].mind = Mind::Exhausted;
        let last = w.organizations[0].formations.len() - 1;
        w.set_formation(1, 0, last).unwrap();
        w.carry_on(0);
        assert_eq!(w.organizations[0].rested_in, last);
        // Nothing sends its units again once it's steady.
        w.stand_still(0);
        w.organizations[0].morale = 100.0;
        w.carry_on(0);
        assert_eq!(w.organizations[0].mind, Mind::Steady);
        assert!(!w.units[1].moving());
    }

    #[test]
    fn a_rout_out_of_time_stands_where_it_stopped() {
        let mut w = standoff();
        w.rules.morale_rules.routing_time = 0.5;
        engaged(&mut w);
        w.organizations[0].morale = 20.2;
        run_until(&mut w, 2.0, |w| w.organizations[0].routing());
        run_until(&mut w, 2.0, |w| !w.organizations[0].routing());
        assert_eq!(w.organizations[0].mind, Mind::Steady);
        assert!(!w.underway(0));
        assert_eq!(w.organizations[0].route_end, None);
        let at = w.units[0].position;
        assert!(near(w.organizations[0].position, at));
    }

    #[test]
    fn a_reforming_regiment_is_aggressive_in_any_formation_and_an_exhausted_one_as_its_formation_is()
     {
        let mut w = standoff();
        w.organizations[0].formations[0].aggressive = false;
        assert!(!w.aggressive(0));
        w.organizations[0].mind = Mind::Reforming { until: 1000.0 };
        assert!(w.aggressive(0));
        w.organizations[0].mind = Mind::Exhausted;
        assert!(!w.aggressive(0));
        w.organizations[0].formations[0].aggressive = true;
        assert!(w.aggressive(0));
    }

    #[test]
    fn an_exhausted_regiment_keeps_its_formation_whatever_the_data_sets_for_it() {
        let mut w = standoff();
        (w.rules.formationless_states).insert("mind_exhausted".into());
        w.organizations[0].mind = Mind::Exhausted;
        assert_eq!(w.activity(0), "mind_resting");
        assert!(!w.organizations[0].broken() && !w.formationless(0));
        engaged(&mut w);
        assert_eq!(w.activity(0), "mind_engaged");
        assert!(!w.organizations[0].broken() && !w.formationless(0));
    }

    #[test]
    fn a_regiment_losing_its_last_man_doesnt_rout() {
        let mut w = standoff();
        w.organizations[0].morale = 20.5;
        w.take_notices();
        w.destroy(0);
        assert!(!w.organizations[0].routing());
        let routed = |n: &Notice| matches!(n, Notice::Routed { .. });
        assert!(!w.notices().iter().any(routed));
    }

    #[test]
    fn killing_a_friend_wins_no_morale() {
        let mut w = standoff();
        rate(&mut w, "soldier", 10.0);
        w.organizations[0].morale = 30.0;
        w.organizations[1].owner = 1;
        hit_by(&mut w, 1, 0);
        w.mourn(1);
        assert_eq!(w.organizations[0].morale, 30.0);
    }

    #[test]
    fn routing_units_go_on_reloading() {
        let mut w = standoff();
        w.organizations[0].mind = Mind::Routing {
            to: None,
            until: 1000.0,
            retry: 1000.0,
        };
        w.units[0].fired_ago = vec![0.0];
        w.tick();
        assert!(w.units[0].fired_ago[0] > 0.0);
    }

    #[test]
    fn regiments_at_the_map_edge_rout_along_it() {
        let mut w = standoff();
        let top = w.pathing.size() - 1.0;
        w.units[0].position = [20.0, top];
        w.units[1].position = [20.0, top - 10.0];
        put_organization(&mut w, 0, [20.0, top]);
        put_organization(&mut w, 1, [20.0, top - 10.0]);
        engaged(&mut w);
        w.organizations[0].morale = 20.2;
        run(&mut w, 1.0);
        let Mind::Routing { to: Some(to), .. } = w.organizations[0].mind else {
            panic!("{:?}", w.organizations[0].mind);
        };
        let size = w.pathing.size();
        assert!(to.iter().all(|c| (0.0..size).contains(c)), "{to:?}");
    }

    #[test]
    fn a_broken_regiment_runs_a_quarter_faster() {
        let mut w = standoff();
        let speed = w.regiment_speed(0);
        let template = w.organizations[0].template.clone();
        let broken = tgdata::CombatEffect {
            speed: 0.25,
            ..Default::default()
        };
        w.rules.broken_effects.insert(template, broken);
        assert_eq!(w.regiment_speed(0), speed);
        w.organizations[0].mind = Mind::Exhausted;
        assert_eq!(w.regiment_speed(0), speed);
        w.rout(0);
        assert_eq!(w.regiment_speed(0), speed * 1.25);
    }

    #[test]
    fn routing_members_keep_where_they_stood_from_the_leader() {
        let mut w = standoff();
        let mut second = w.units[0].clone();
        second.position = [w.units[0].position[0] + 3.0, w.units[0].position[1]];
        w.units.push(second);
        let u = w.units.len() - 1;
        w.organizations[0].units.push(u);
        let leader = w.units[0].position;
        engaged(&mut w);
        let offset = [0, 1].map(|i| w.units[u].position[i] - w.units[0].position[i]);
        w.organizations[0].morale = 20.2;
        w.lose_morale(0, 1.0, false);
        assert!(
            w.organizations[0].routing(),
            "{:?}",
            w.organizations[0].mind
        );
        // Off at its next look.
        w.plan_pending();
        let to = w.units[0].course.goal.expect("the leader runs");
        let goal = w.units[u].course.goal.expect("the second runs too");
        let off = displacement(to, goal);
        assert!(near(off, offset), "{off:?} {offset:?} from {leader:?}");
    }

    #[test]
    fn enemies_that_send_out_units_keep_guard_zones() {
        let mut w = standoff();
        let template = w.units[1].template.clone();
        w.rules.guard_zones.insert(template, 30.0);
        let zones = w.guard_zones(w.organizations[0].owner);
        assert_eq!(zones, vec![(w.units[1].position, 30.0)]);
        // Not one's own side's, and not the dead.
        assert!(
            w.guard_zones(w.organizations[1].owner)
                .iter()
                .all(|z| z.0 != w.units[1].position)
        );
        w.units[1].die(0.0);
        assert!(w.guard_zones(w.organizations[0].owner).is_empty());
    }

    #[test]
    fn rout_points_must_be_reachable() {
        let mut pathing = tgmap::Pathing::uniform(20, tgmap::Domain::Land);
        // A wall of water across the middle.
        for x in 0..20 {
            pathing.set(tgmap::Tile { x, y: 10 }, tgmap::Domain::Naval);
        }
        let below = [10.0, 5.0];
        let land = tgmap::Domain::Land;
        let size = pathing.size();
        let above = [10.0, size - 5.0];
        assert!(!path::reaches(&pathing, land, below, above));
        assert!(path::reaches(&pathing, land, below, [15.0, 8.0]));
    }

    #[test]
    fn rout_points_stay_on_the_map() {
        assert_eq!(edge_cut([10.0, 10.0], [-1.0, 0.0], 30.0, 100.0), 10.0);
        assert_eq!(edge_cut([10.0, 10.0], [0.0, 1.0], 30.0, 100.0), 30.0);
        assert!((angle_between([1.0, 0.0], [-1.0, 0.0]) - 180.0).abs() < 1e-3);
    }
}
