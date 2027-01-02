//! Supply: which buildings give it and over what ground, and how those
//! that only pass it on stay connected to those that give it of
//! themselves.

use std::collections::BTreeMap;
use std::sync::Arc;

use data::{Id, Supply, SupplyEffect, Weapon};
use map::{Tile, Zone};

use crate::summons::{REGIMENT_RINGS, ring_step, rings};
use crate::targets::Thing;
use crate::{
    Building, Held, Piece, State, Target, World, deploy_point, displacement, distance,
    within_strictly,
};

/// Something that has bombarded an organization or building lately.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bombarder {
    /// The organization or building that did.
    pub by: Piece,
    /// The game time its last hit landed.
    pub time: f32,
    /// Game seconds from then that it's remembered.
    pub length: f32,
}

impl Bombarder {
    /// Whether it's still remembered at game time `now`.
    pub(crate) fn remembered(&self, now: f32) -> bool {
        now < self.time + self.length
    }
}

/// Where a building stands with supply, as of its last look.
#[derive(Debug, Clone, Default)]
pub struct Supplying {
    /// The ground it supplies, while it does.
    pub zone: Option<Arc<Zone>>,
    /// For a relay, whether supply reaches it.
    pub connected: bool,
    /// For a relay, the seconds it can go on for once cut off.
    pub stockpile: f32,
    /// Whether it's been looked at since it was put down or changed hands.
    pub(crate) judged: bool,
    /// Whether it was unpacking or packing when last looked at.
    pub(crate) busy: bool,
    /// The tile its zone was laid around, and how far.
    pub(crate) laid: Option<(Tile, f32)>,
}

impl Supplying {
    /// The tile its zone is laid around and how far it reaches, which
    /// between them say what ground it covers.
    pub fn laid(&self) -> Option<(Tile, f32)> {
        self.laid.filter(|_| self.zone.is_some())
    }
}

impl World {
    /// How the building at `b` gives supply, if it does.
    pub fn supply_of(&self, b: usize) -> Option<Supply> {
        self.rules
            .supplies
            .get(&self.buildings[b].template)
            .copied()
    }

    /// Whether a building that passes supply on has none to pass: nothing
    /// reaches it and its stockpile is spent, or it's an independent
    /// side's. One that needs supply but gives none goes without off its
    /// side's ground.
    pub fn out_of_supply(&self, b: usize) -> bool {
        let building = &self.buildings[b];
        let s = &building.supply;
        let (judged, sided) = match self.supply_of(b) {
            Some(p) => (p.relay, !p.relay || self.contends(building.owner)),
            None => (self.needs_supply(b), true),
        };
        s.judged && judged && (!sided || (!s.connected && s.stockpile <= 0.0))
    }

    /// Whether the building at `b` needs supply but gives none of its own,
    /// so is judged by the ground it stands on.
    fn needs_supply(&self, b: usize) -> bool {
        let building = &self.buildings[b];
        self.supply_of(b).is_none() && self.economy_of(&building.template).supply_required
    }

    /// Whether `player`'s supply covers `at`: its own zones' and its
    /// allies'.
    pub fn supplied(&self, player: u32, at: [f32; 2]) -> bool {
        self.buildings.iter().any(|b| {
            let zone = b.supply.zone.as_ref();
            zone.is_some_and(|z| self.shares_supply(player, b.owner) && z.holds(at))
        })
    }

    /// Whether `player` or an ally has a source of supply standing,
    /// whatever it's doing ([computer-players#supply-somewhere]).
    ///
    /// [computer-players#supply-somewhere]: ../../../docs/spec/computer-players.toml
    pub fn supply_somewhere(&self, player: u32) -> bool {
        (0..self.buildings.len()).any(|b| {
            let building = &self.buildings[b];
            !building.gone()
                && self.shares_supply(player, building.owner)
                && self.supply_of(b).is_some_and(|s| !s.relay)
        })
    }

    /// How far the supply of the building at `b` reaches, if it gives any:
    /// its own range and what its side's technologies and its properties
    /// add to it.
    pub fn supply_range(&self, b: usize) -> Option<f32> {
        let building = &self.buildings[b];
        let on = self.weighed(Target::Building(b));
        let effects = self.effects(
            building.owner,
            &building.template,
            &building.properties,
            &on,
        );
        Some(self.supply_of(b)?.range + effects.map(|e| e.range).sum::<f32>())
    }

    /// What bears on the supply of something of `owner`'s made from
    /// `template`: its side's technologies that are on its kind, and the
    /// properties it has for a time.
    fn effects<'a, H: IntoIterator<Item = &'a Held> + 'a>(
        &'a self,
        owner: u32,
        template: &Id,
        held: H,
        on: &[Thing],
    ) -> impl Iterator<Item = &'a SupplyEffect> + use<'a, H> {
        let table = &self.rules.supply_effects;
        self.bearing(table, |e| &e.requires, owner, template, held, on)
    }

    /// Whether `a`'s zones supply `b`'s organizations too.
    pub fn shares_supply(&self, a: u32, b: u32) -> bool {
        self.sides.friendly(a, b)
    }

    /// Looks at each building's supply: those just put down, taken, or
    /// starting or done packing or unpacking at once, the rest on their
    /// beats.
    pub(crate) fn supply(&mut self) {
        let all = 0..self.buildings.len();
        // And those that have started packing or finished unpacking, whose
        // zones go and come that moment.
        let fresh: Vec<usize> = (all.clone())
            .filter(|&b| {
                let building = &self.buildings[b];
                !building.supply.judged || building.supply.busy != building.busy()
            })
            .collect();
        // Each zone laid may connect another relay, so chains standing as
        // a match starts link up without waiting a beat a link.
        for _ in 0..=fresh.len() {
            if !fresh.iter().any(|&b| self.judge(b, false)) {
                break;
            }
        }
        for &b in &fresh {
            self.buildings[b].supply.judged = true;
        }
        for b in all {
            if !self.on_beat(b) {
                continue;
            }
            self.run_out(Thing::Building(b));
            if !fresh.contains(&b) {
                self.judge(b, true);
            }
        }
    }

    /// Works out afresh whether the building at `b` gives supply, laying
    /// or lifting its zone to match, and on its beat filling or draining a
    /// relay's stockpile. Returns whether its zone came, went or changed.
    fn judge(&mut self, b: usize, beat: bool) -> bool {
        if self.needs_supply(b) {
            let covered = self.covered(b);
            let busy = self.buildings[b].busy();
            let s = &mut self.buildings[b].supply;
            (s.connected, s.busy) = (covered, busy);
            return false;
        }
        let (Some(supply), Some(range)) = (self.supply_of(b), self.supply_range(b)) else {
            return false;
        };
        let building = &self.buildings[b];
        // Unpacking or packing, it gives nothing and holds nothing, and
        // is in supply by the ground it stands on, as an organization is.
        let busy = building.busy();
        let sided = self.contends(building.owner);
        // An independent side's relay is never in supply, wherever it is.
        let connected = match busy {
            true => self.covered(b),
            false => !supply.relay || (sided && self.reached(b, &mut Vec::new())),
        };
        let mut stockpile = match busy {
            true => 0.0,
            false => building.supply.stockpile,
        };
        if supply.relay && beat && !busy {
            stockpile = match connected {
                true => (stockpile + self.rules.supply_rules.recharge).min(supply.stockpile_max),
                false => stockpile - 1.0,
            }
            .max(0.0);
        }
        let gives = sided
            && !busy
            && building.state == State::Standing
            && (self.rules.supply_rules.under_siege || building.besieged.is_none())
            && range >= 0.0
            && (connected || stockpile > 0.0)
            // `supply#city-centre-contested`
            && !self.contested(b);
        // Laid again when its range changes or it moves, as one dropped
        // from the air does on its way down.
        let around = gives.then(|| (Tile::at(building.position), range));
        let moved = around != building.supply.laid;
        let laid = (gives && moved).then(|| self.pathing.zone(building.position, range));
        let s = &mut self.buildings[b].supply;
        s.connected = connected;
        s.stockpile = stockpile;
        s.busy = busy;
        s.laid = around;
        match gives {
            true => s.zone = laid.or(s.zone.take()),
            false => s.zone = None,
        }
        moved
    }

    /// Whether a zone of another building of its side or an ally's covers
    /// the building at `b`, wherever that zone's supply comes from.
    fn covered(&self, b: usize) -> bool {
        self.covering(b).next().is_some()
    }

    /// The other buildings of the building at `b`'s side or an ally's whose
    /// zones cover it.
    fn covering(&self, b: usize) -> impl Iterator<Item = usize> + '_ {
        let owner = self.buildings[b].owner;
        (0..self.buildings.len()).filter(move |&p| {
            let other = &self.buildings[p];
            let zone = other.supply.zone.as_ref();
            p != b
                && self.shares_supply(owner, other.owner)
                && zone.is_some_and(|z| self.in_zone(z, Target::Building(b)))
        })
    }

    /// Whether supply reaches the relay at `b`: a zone of another of its
    /// side's or an ally's covers it, laid by what gives supply of itself
    /// or by a relay supply reaches in turn, not counting those in `seen`.
    /// A relay living off its stockpile keeps its zone but passes nothing
    /// on.
    fn reached(&self, b: usize, seen: &mut Vec<usize>) -> bool {
        seen.push(b);
        self.covering(b).any(|p| {
            if seen.contains(&p) {
                return false;
            }
            match self.supply_of(p) {
                Some(s) if s.relay => self.reached(p, seen),
                Some(_) => true,
                None => false,
            }
        })
    }
}

/// The least and most of a second's attrition a member takes, as a share
/// of its organization's rate.
const ATTRITION: (f32, f32) = (0.75, 1.75);

impl World {
    /// Where the organization at `r`'s leader is, or, with nobody left to
    /// lead it, where the organization is.
    pub fn leader_position(&self, r: usize) -> [f32; 2] {
        match self.leader_unit(r) {
            Some(u) => self.units[u].position,
            None => self.centre(r),
        }
    }

    /// Whether the organization at `r` is one that needs supply.
    pub(crate) fn uses_supply(&self, r: usize) -> bool {
        (self.logistics_of(&self.organizations[r].template)).is_some_and(|l| l.supply_used)
    }

    /// Whether the organization at `r` is one that needs supply and, as of its
    /// last look, is going without.
    pub fn lacks_supply(&self, r: usize) -> bool {
        let organization = &self.organizations[r];
        self.uses_supply(r)
            && !self.destroyed(r)
            && !organization.arriving
            && !organization.in_supply
    }

    /// Whether the organization at `r` is a lone unit judged for supply
    /// ([supply#what-is-judged]) and, as of its last look, out of it.
    ///
    /// [supply#what-is-judged]: ../../../docs/spec/supply.toml
    pub(crate) fn lone_out_of_supply(&self, r: usize) -> bool {
        let organization = &self.organizations[r];
        self.lone_shortfall_damage(r).is_some()
            && !self.destroyed(r)
            && !organization.arriving
            && !organization.in_supply
    }

    /// Whether anything has the organization at `r` as a target of its
    /// engagement.
    pub(crate) fn engaged_by(&self, r: usize) -> bool {
        let them = Piece::Organization(r);
        (0..self.organizations.len())
            .any(|e| self.organizations[e].engaged.contains(&them) && !self.destroyed(e))
            || self.building_engaging(r)
    }

    /// Whether a building, or a unit's defender weapons, are firing on the
    /// organization at `r`: one of its weapons has one of them as its
    /// target, not merely noticed. A building that defends itself fires on
    /// while disabled.
    pub(crate) fn building_engaging(&self, r: usize) -> bool {
        self.defenders_aim_at(|t| matches!(t, Target::Unit(u) if self.units[u].organization == r))
    }

    /// Whether a building's weapon, or a unit's defender weapon, has a
    /// thing that `is` it as its target.
    pub(crate) fn defenders_aim_at(&self, is: impl Fn(Target) -> bool) -> bool {
        let at_it = |aimed: &[Option<Target>]| aimed.iter().flatten().any(|&t| is(t));
        (self.buildings.iter()).any(|b| {
            let firing = b.standing() || b.fighter.notice.is_some() && !b.gone();
            firing && at_it(&b.aimed)
        }) || (self.units.iter())
            .any(|u| u.alive() && u.defender.as_ref().is_some_and(|d| at_it(&d.aimed)))
    }

    /// Whether a shot `s` fires with `weapon` is bombardment. For what
    /// picks its own shots the order decides, whatever the weapon, and only
    /// while it's shelling: fighting an enemy that came near, it fires as
    /// in any engagement. A building or unit defending itself or an
    /// aircraft on its attack run doesn't pick, so there the weapon does.
    pub(crate) fn bombards(&self, s: Target, weapon: &Weapon) -> bool {
        match s {
            Target::Unit(u) if self.units[u].aloft || weapon.defends => weapon.bombard,
            Target::Unit(u) => {
                let organization = &self.organizations[self.units[u].organization];
                organization.task.bombarding && organization.engaged.is_empty()
            }
            Target::Building(b) => weapon.bombard && self.buildings[b].fighter.notice.is_some(),
        }
    }

    /// How many seconds a bombardment hit by `from`, whose weapon takes
    /// `recharge` seconds between shots, holds what it lands on: longer
    /// while `from` is carrying out a bombard order, until the weapon could
    /// have fired again too.
    pub(crate) fn bombard_hold(&self, from: Target, recharge: f32) -> f32 {
        let ordered = match from {
            Target::Unit(u) => {
                self.organizations[self.units[u].organization]
                    .task
                    .bombarding
            }
            Target::Building(_) => false,
        };
        let timeout = self.rules.supply_rules.bombard_timeout;
        if ordered { timeout + recharge } else { timeout }
    }

    /// Whether the unit at `u` is with its organization: its leader, or
    /// standing on the ground in its control zone.
    pub(crate) fn with_organization(&self, u: usize) -> bool {
        let zone = self.control_zone(self.units[u].organization);
        self.with_organization_in(&zone, u)
    }

    /// Whether the unit at `u` counts as with its organization: its leader
    /// always, the rest as of their last look, or now for one yet to have
    /// one, and never while it falls by parachute.
    pub(crate) fn judged_with(&self, u: usize) -> bool {
        let unit = &self.units[u];
        let leads = self.leader_unit(unit.organization) == Some(u);
        leads
            || (unit.descent.is_none()
                && unit
                    .judged_with
                    .unwrap_or_else(|| self.with_organization(u)))
    }

    /// Looks at whether the unit at `u` is with its organization, for
    /// [`World::judged_with`], laying its organization's zone into `zones`
    /// if it isn't there yet.
    pub(crate) fn judge_with(&mut self, u: usize, zones: &mut BTreeMap<usize, Arc<Zone>>) {
        let r = self.units[u].organization;
        let zone = zones.entry(r).or_insert_with(|| self.control_zone(r));
        let with = self.with_organization_in(zone, u);
        let leader = self.leader_unit(r).filter(|_| with);
        let stood = leader.map(|l| displacement(self.units[l].position, self.units[u].position));
        let unit = &mut self.units[u];
        unit.stood = stood.or(unit.stood);
        if with && unit.judged_with == Some(false) {
            unit.came_back = true;
        }
        unit.judged_with = Some(with);
    }

    /// Looks at whether each living unit on its beat is with its
    /// organization.
    fn judge_members(&mut self) {
        let mut zones = BTreeMap::new();
        for u in 0..self.units.len() {
            if self.on_beat(u) && self.units[u].alive() {
                self.judge_with(u, &mut zones);
            }
        }
    }

    /// As [`World::with_organization`], given its organization's
    /// [`World::control_zone`].
    fn with_organization_in(&self, zone: &Zone, u: usize) -> bool {
        let leads = self.leader_unit(self.units[u].organization) == Some(u);
        leads || (self.units[u].descent.is_none() && self.in_zone(zone, Target::Unit(u)))
    }

    /// Notes a bombardment's hit on `on` by `from`, whose weapon takes
    /// `recharge` seconds between shots. One on a regiment's unpacked HQ
    /// counts against the regiment ([supply#bombarded-buildings]).
    ///
    /// [supply#bombarded-buildings]: ../../../docs/spec/supply.toml
    pub(crate) fn shell(&mut self, on: Piece, from: Target, recharge: f32) {
        let by = self.piece(from);
        let (now, length) = (self.time, self.bombard_hold(from, recharge));
        let regiment = match on {
            Piece::Organization(r) => Some(r),
            Piece::Building(b) => self.hq_unpacked_as(b),
        };
        let bombarded = match (regiment, on) {
            (Some(r), _) | (None, Piece::Organization(r)) => &mut self.organizations[r].bombarded,
            (None, Piece::Building(b)) => {
                let building = &mut self.buildings[b];
                // Lifted once nothing that bombarded it is remembered.
                building.besieged.get_or_insert(now);
                &mut building.bombarded
            }
        };
        match bombarded.iter_mut().find(|b| b.by == by) {
            Some(known) => known.time = now,
            None => bombarded.push(Bombarder {
                by,
                time: now,
                length,
            }),
        }
    }

    /// What has bombarded the building at `b` lately, or its regiment for
    /// a regiment's unpacked HQ.
    pub(crate) fn bombarders_of(&self, b: usize) -> &[Bombarder] {
        match self.hq_unpacked_as(b) {
            Some(r) => &self.organizations[r].bombarded,
            None => &self.buildings[b].bombarded,
        }
    }

    /// Drops each thing that bombarded `on` long enough ago, or is gone.
    pub(crate) fn forget_bombarders(&mut self, on: Piece) {
        fn of(world: &mut World, on: Piece) -> &mut Vec<Bombarder> {
            match on {
                Piece::Organization(r) => &mut world.organizations[r].bombarded,
                Piece::Building(b) => &mut world.buildings[b].bombarded,
            }
        }
        let now = self.time;
        let mut bombarded = std::mem::take(of(self, on));
        bombarded.retain(|b| b.remembered(now) && !self.left(b.by));
        *of(self, on) = bombarded;
    }

    /// What the rates replacements for the organization at `r` build up at
    /// are multiplied by: 1 and what its side's technologies and its
    /// properties add ([supply#resupply-rate-modifiers]).
    ///
    /// [supply#resupply-rate-modifiers]: ../../../docs/spec/supply.toml
    pub fn resupply_multiplier(&self, r: usize) -> f32 {
        let organization = &self.organizations[r];
        let effects = self.effects(
            organization.owner,
            &organization.template,
            &organization.properties,
            &[Thing::Organization(r)],
        );
        let added: f32 = effects.map(|e| e.resupply).sum();
        self.multiplier(added)
    }

    /// What the rate the unit at `u` heals at in supply is multiplied by, as
    /// [`World::resupply_multiplier`] but by what the unit itself holds.
    pub fn healing_multiplier(&self, u: usize) -> f32 {
        let unit = &self.units[u];
        let owner = self.organizations[unit.organization].owner;
        let held = self.reaching(&self.rules.supply_effects, |e| &e.requires, u);
        let on = self.weighed(Target::Unit(u));
        let effects = self.effects(owner, &unit.template, held, &on);
        let added: f32 = effects.map(|e| e.resupply).sum();
        self.multiplier(added)
    }

    /// The morale a second being in supply adds to what the organization at
    /// `r` regains while it's doing something that lets it regain any.
    /// Supply does nothing else to morale.
    pub fn morale_bonus(&self, r: usize) -> f32 {
        match self.organizations[r].in_supply {
            true => self.rules.supply_rules.morale_bonus,
            false => 0.0,
        }
    }

    /// Looks at each organization's supply on its beat: those in supply heal
    /// and fill their ranks, and those out of it wear away while their
    /// side can't pay its upkeep, as some lone units do
    /// ([supply#ship-attrition]).
    ///
    /// [supply#ship-attrition]: ../../../docs/spec/supply.toml
    pub(crate) fn resupply(&mut self) {
        self.judge_members();
        // Worked out once for all those looked at this tick.
        let mut shorts: BTreeMap<u32, Option<f32>> = BTreeMap::new();
        for r in 0..self.organizations.len() {
            if !self.on_beat(r) {
                continue;
            }
            let now = self.time;
            self.organizations[r].properties.retain(|h| h.until > now);
            self.forget_bombarders(Piece::Organization(r));
            let organization = &self.organizations[r];
            let used = self.logistics_of(&organization.template);
            let present = !self.destroyed(r);
            let Some(logistics) = used.filter(|l| l.supply_used && present) else {
                self.organizations[r].in_supply = false;
                if let Some(rate) = self.lone_shortfall_damage(r).filter(|_| present) {
                    let owner = self.organizations[r].owner;
                    let sided = self.contends(owner);
                    let in_supply = sided && self.supplied(owner, self.leader_position(r));
                    self.organizations[r].in_supply = in_supply;
                    let short = *shorts.entry(owner).or_insert_with(|| self.short(owner));
                    if self.rules.supply_rules.lone_units_wear
                        && sided
                        && !in_supply
                        && short.is_some()
                    {
                        self.wear(r, rate);
                    }
                }
                continue;
            };
            let organization = &self.organizations[r];
            let owner = organization.owner;
            let sided = self.contends(owner);
            let short = *shorts.entry(owner).or_insert_with(|| self.short(owner));
            // Some properties stand in for an HQ, and for a zone while the
            // side can pay its upkeep.
            let on = [Thing::Organization(r)];
            let held = &organization.properties;
            let flagged =
                (self.effects(owner, &organization.template, held, &on)).any(|e| e.supplied);
            // One still being let go of is with its aircraft, not in supply.
            let in_supply = sided
                && !self.with_transport(r)
                && !self.engaged_by(r)
                && organization.bombarded.is_empty()
                && (organization.hq.is_some() || logistics.detached || flagged)
                && (flagged && short.is_none() || self.supplied(owner, self.leader_position(r)));
            let activity = Id::from(self.activity(r));
            let resting = organization.engaged.is_empty()
                && (self.rules.resupplying.get(&activity)).is_none_or(|&allowed| allowed);
            self.organizations[r].in_supply = in_supply;
            match (in_supply, short) {
                (true, _) if resting => {
                    self.replenish(r, 1.0 - short.unwrap_or(0.0));
                }
                (false, Some(_)) if sided => self.wear(r, logistics.shortfall_damage),
                _ => {}
            }
        }
    }

    /// The share of its health the organization at `r` loses a second going
    /// without supply, if it's a lone unit that loses any.
    fn lone_shortfall_damage(&self, r: usize) -> Option<f32> {
        let rate = (self.rules.unit_shortfall_damage).get(&self.organizations[r].template)?;
        self.lone(r).then_some(*rate)
    }

    /// A second of resupply for the organization at `r`, at `pace` of what
    /// its modifiers make it: its leader first, then the first of its
    /// members hurt, then the first lost.
    fn replenish(&mut self, r: usize, pace: f32) {
        let organization = &self.organizations[r];
        let rate = |u: usize| {
            let unit = &self.units[u];
            let rate = self.rules.resupply_rates.get(&unit.template);
            let health = self.max_health(u);
            (rate.copied().unwrap_or(0.0) * pace.max(0.0), health)
        };
        let hurt = |&p: &usize| {
            let (u, (rate, health)) = (organization.units[p], rate(organization.units[p]));
            self.units[u].alive() && rate > 0.0 && self.units[u].health < health
        };
        let lost = |&p: &usize| {
            let unit = &self.units[organization.units[p]];
            !unit.alive() && unit.left.is_none() && rate(organization.units[p]).0 > 0.0
        };
        // One place comes before the rest, in their order: to heal, that of
        // whoever leads now, and to fill, the primary slot's
        // ([supply#resupply-order]).
        //
        // [supply#resupply-order]: ../../../docs/spec/supply.toml
        let after = |first: Option<usize>| {
            let rest = (0..organization.units.len()).filter(move |&p| Some(p) != first);
            first.into_iter().chain(rest)
        };
        let near = |&p: &usize| self.judged_with(organization.units[p]);
        if let Some(p) = after(self.leader(r)).find(|p| hurt(p) && near(p)) {
            let (u, (rate, health)) = (organization.units[p], rate(organization.units[p]));
            let healed = rate * self.healing_multiplier(u) * health;
            let unit = &mut self.units[u];
            unit.health = (unit.health + healed).min(health);
        } else if let Some(p) = after(organization.primary).find(|p| lost(p)) {
            let (rate, health) = rate(organization.units[p]);
            let gained = rate * self.resupply_multiplier(r) * health;
            let built = self.organizations[r].replacing[p] + gained;
            self.organizations[r].replacing[p] = built;
            // One with nowhere to stand stays built up and tries again.
            if built >= health && self.arrive(r, p) {
                self.organizations[r].replacing[p] = 0.0;
                self.score_made(self.organizations[r].units[p]);
            }
        }
    }

    /// Puts the member in place `p` of the organization at `r` on the map, in
    /// full health: out of a building near the organization that recruits its
    /// kind, by the way its recruits leave it, if there is one, else in
    /// its place or the nearest spot with room round it, and on its way to
    /// where the organization's going. Returns whether it found anywhere
    /// to appear ([supply#replacement-appears]).
    ///
    /// [supply#replacement-appears]: ../../../docs/spec/supply.toml
    pub(crate) fn arrive(&mut self, r: usize, p: usize) -> bool {
        let organization = &self.organizations[r];
        let (at, facing) = (self.regiment_position(r), organization.facing);
        let offset = |p: usize| organization.offset_of(p);
        let nearest = self.recruiter(r);
        // Out of a building it comes as a recruit does: made at one point
        // and walking out by way of another.
        let points = nearest.and_then(|b| {
            let point = |offset| deploy_point(b.position, b.facing, offset);
            Some((b.id, point(b.deploy?.creation), point(b.deploy?.deployment)))
        });
        let out = points.map(|(_, creation, _)| creation);
        let mut u = organization.units[p];
        // Its own place in the formation round the regiment's position, or
        // the nearest spot round it with room to stand.
        let stand = match out {
            Some(out) => out,
            None => {
                let own = map::from_local(at, facing, offset(p));
                let unit = &self.units[u];
                let (shape, domain) = (unit.shape.filter(|_| !unit.ethereal), unit.domain);
                let spots = rings(own, facing, ring_step(shape), REGIMENT_RINGS);
                // What's in the air is no obstacle to it.
                let units = self.unit_spots(|v| !self.units[v].in_air());
                let statics = (self.buildings.iter())
                    .filter(|b| !b.gone())
                    .filter_map(|b| b.obstacle.clone());
                let blocking: Vec<_> =
                    (statics.chain(self.scenery.iter().cloned()).chain(units)).collect();
                match self.first_clear_on(spots, facing, shape, domain, &blocking) {
                    Some(stand) => stand,
                    None => return false,
                }
            }
        };
        let organization = &self.organizations[r];
        let place = organization.place_of(p);
        let full = self.max_health(u);
        // One dead is a new thing in its place, with an id of its own,
        // leaving the body where it fell for as long as it lies there.
        if self.units[u].died.is_some() {
            if self.unit_on_map(u) {
                let fresh = self.units[u].clone();
                self.units.push(fresh);
                u = self.units.len() - 1;
                self.organizations[r].units[p] = u;
            }
            self.units[u].id = self.next_id;
            self.next_id += 1;
        } else if self.units[u].awaited {
            // It's had its id since its organization was made.
            self.join_side(self.units[u].id);
        }
        let unit = &mut self.units[u];
        unit.forget_dying();
        unit.struck = None;
        // It comes on foot, whatever the one before was doing as it died.
        unit.descent = None;
        // What the one before held went with it.
        unit.properties.clear();
        // Joining a fight already under way, it waits to be handed a target.
        unit.handed = None;
        unit.awaited = false;
        unit.judged_with = None;
        unit.stood = None;
        unit.health = full;
        unit.stand_at(stand, facing);
        match points {
            Some((out_of, creation, deployment)) => {
                // Untested to the deployment point, and only from there to
                // its place ([supply#replacement-appears]).
                let unit = &mut self.units[u];
                unit.take(vec![deployment], true);
                unit.end_facing = facing;
                (unit.walking_out, unit.walked_out_of, unit.rejoins) = (true, Some(out_of), true);
                (unit.stepped_from, unit.walk_out_checks) = (Some((creation, facing)), 0);
                if let Some(b) = self.buildings.iter_mut().find(|b| b.id == out_of) {
                    b.walkers.sent(1);
                }
            }
            None => self.take_place(u, place, facing, true),
        }
        true
    }

    /// The nearest building near the organization at `r`'s position that
    /// recruits its kind and has a way for its recruits out, whatever it's
    /// doing.
    pub(crate) fn recruiter(&self, r: usize) -> Option<&Building> {
        let organization = &self.organizations[r];
        let at = self.regiment_position(r);
        let recruits = |b: &&Building| {
            let list = self.rules.recruit_lists.get(&b.template);
            b.standing()
                && b.deploy.is_some()
                && self.shares_supply(organization.owner, b.owner)
                && list.is_some_and(|l| l.contains(&organization.template))
                && within_strictly(
                    at,
                    b.position,
                    organization.control(&self.rules.guard_rules),
                )
        };
        (self.buildings.iter().filter(recruits))
            .min_by(|a, b| distance(at, a.position).total_cmp(&distance(at, b.position)))
    }

    /// A second of going without for the organization at `r`: each member
    /// loses about `rate` of its full health, some more and some less.
    fn wear(&mut self, r: usize, rate: f32) {
        for u in self.organizations[r].units.clone() {
            let (least, most) = ATTRITION;
            let share = least + (most - least) * self.chance();
            let health = self.max_health(u);
            let unit = &mut self.units[u];
            if !unit.alive() || unit.fighter.is_none() {
                continue;
            }
            let amount = rate * health * share;
            unit.health -= amount;
            let dead = unit.health <= 0.0;
            if amount > 0.0 {
                self.note_damage(Target::Unit(u), amount, None, None, false);
            }
            if dead {
                self.kill(u);
            }
        }
    }
}

crate::hash::digest!(Bombarder { by, time, length });

crate::hash::digest!(Supplying { connected, stockpile, judged, busy, laid } skip {
    // Follows from where it stands.
    zone,
});

#[cfg(test)]
mod tests {

    use crate::testing::*;

    use data::{DeployPoints, Id, Shape, Weapon};
    use map::{Domain, Pathing};

    use crate::{
        Command, Ledger, Notice, Organization, Pause, Piece, Refused, Relation, State, Supplying,
        Target, World, deploy_point,
    };

    /// Player 1's Corps HQ at 20,20 and two depots east of it, the first
    /// in the HQ's zone and the second only in the first's, each reaching
    /// 20 and the depots stocking up to 3 seconds.
    fn chain() -> World {
        let mut w = open_ground();
        let corps = building_of("corps", 5, 1, [20.0, 20.0]);
        let depot = |id, x| building_of("depot", id, 1, [x, 20.0]);
        w.add_buildings(&[depot(7, 50.0), depot(6, 34.0), corps]);
        w.rules
            .supplies
            .insert(Id::from("corps"), supply(20.0, false, 0.0));
        w.rules
            .supplies
            .insert(Id::from("depot"), supply(20.0, true, 3.0));
        w
    }

    /// [`division`] with a second company at 26,28 (organization 2), both
    /// infantry, and an operation that resupplies the nearest infantry
    /// organization within 15 for 10 seconds.
    fn resupplied() -> (World, Id) {
        let mut w = division();
        let mut c = raised_company(&mut w, 1);
        c.renumber(80);
        c.place([26.0, 28.0], [0.0, 1.0]);
        w.add_organization(&c);
        let kind = data::Kind {
            properties: Vec::new(),
            flags: vec![Id::from("org_infantry")],
            soft: Shape::Circle { radius: 1.0 },
        };
        w.rules.kinds.insert(Id::from("company"), kind);
        w.rules
            .supply_effects
            .insert(Id::from("resupplied"), effect(0.0, 0.25, true, &[]));
        let operation = data::Operation::Enchant(data::Enchantment {
            targets: data::Targets {
                required: ["FRIEND", "ORGANIZATION", "ORG_INFANTRY"]
                    .map(Id::from)
                    .to_vec(),
                excluded: Vec::new(),
            },
            area: 15.0,
            max_targets: 1,
            property: Id::from("resupplied"),
            seconds: 10.0,
            kind: None,
            morale: 0.0,
            damage: Vec::new(),
            delay: 0.0,
        });
        w.rules.operations.insert(Id::from("resupply"), operation);
        (w, Id::from("resupply"))
    }

    #[test]
    fn relays_pass_supply_on_down_a_chain_from_a_source() {
        let mut w = chain();
        // At once, though the far depot comes first.
        w.tick();
        assert!(w.buildings.iter().all(|b| b.supply.zone.is_some()));
        assert!(w.buildings[0].supply.connected && w.buildings[1].supply.connected);
        assert!(w.supplied(1, [64.0, 20.0]));
        assert!(!w.supplied(1, [20.0, 64.0]));
        // Allies share it, enemies don't.
        assert_eq!(w.sides.relation(1, 3), Relation::Ally);
        assert!(w.supplied(3, [64.0, 20.0]));
        assert!(!w.supplied(2, [64.0, 20.0]));
    }

    #[test]
    fn relays_cut_off_live_on_their_stockpiles_but_pass_nothing_on() {
        let mut w = chain();
        run(&mut w, 5.0);
        assert_eq!(w.buildings[0].supply.stockpile, 3.0);
        w.buildings[2].state = State::Disabled;
        run(&mut w, 1.5);
        assert!(w.buildings[2].supply.zone.is_none());
        // Both still supply what's around them, the far one cut off
        // though the near one's zone still covers it.
        for b in 0..2 {
            let s = &w.buildings[b].supply;
            assert!(!s.connected && s.zone.is_some() && s.stockpile > 0.0);
            assert!(!w.out_of_supply(b));
        }
        // Out of supply (19) to triggers only once judged so.
        let out = |w: &World, b| w.in_trigger_state(crate::targets::Thing::Building(b), 19);
        assert!(!out(&w, 0));
        run(&mut w, 3.0);
        for b in 0..2 {
            assert!(w.out_of_supply(b) && w.buildings[b].supply.zone.is_none());
            assert!(out(&w, b));
        }
        assert!(!w.supplied(1, [64.0, 20.0]));
        w.buildings[2].state = State::Standing;
        run(&mut w, 3.0);
        assert!(w.buildings.iter().all(|b| b.supply.zone.is_some()));
        assert!(!w.out_of_supply(0));
    }

    #[test]
    fn relays_a_map_places_start_with_the_stockpile_it_stores() {
        let mut w = open_ground();
        (w.rules.supplies).insert(Id::from("depot"), supply(20.0, true, 4.0));
        let mut depot = building_of("depot", 7, 1, [20.0, 20.0]);
        depot.stockpile = 0.5;
        w.add_buildings(&[depot]);
        assert_eq!(w.buildings[0].supply.stockpile, 2.0);
        // Cut off, it lives on what it has.
        run(&mut w, 1.0);
        assert!(w.buildings[0].supply.zone.is_some());
        run(&mut w, 2.0);
        assert!(w.out_of_supply(0) && w.buildings[0].supply.zone.is_none());
    }

    #[test]
    fn a_relay_stored_out_of_supply_is_until_its_back_in() {
        let mut w = chain();
        let out = Id::from(crate::states::OUT_OF_SUPPLY);
        let corps = w.buildings[2].clone();
        w.buildings.truncate(2);
        w.buildings[0].stored = vec![out.clone()];
        run(&mut w, 1.0);
        assert!(w.building_states(0).contains(&out));
        assert!(w.buildings[0].stored.contains(&out));
        // Reached, and cut off again once its stockpile's spent.
        w.buildings.push(corps);
        run(&mut w, 2.0);
        assert!(w.buildings[0].stored.is_empty());
        w.buildings[2].state = State::Disabled;
        run(&mut w, 5.0);
        assert!(w.building_states(0).contains(&out));
        assert!(w.buildings[0].stored.is_empty());
    }

    #[test]
    fn an_independent_sides_relay_is_never_in_supply_though_its_source_is() {
        let mut w = chain();
        w.sides.players[0].independent = true;
        // Stocked, it still goes without.
        w.buildings[1].supply.stockpile = 3.0;
        w.tick();
        assert!(w.out_of_supply(0) && w.out_of_supply(1) && !w.out_of_supply(2));
        assert!(w.buildings.iter().all(|b| b.supply.zone.is_none()));
        assert!(!w.buildings[1].supply.connected);
    }

    #[test]
    fn providers_under_siege_supply_only_if_the_game_says_so() {
        let mut w = chain();
        run(&mut w, 1.0);
        w.buildings[2].besieged = Some(w.time + 100.0 * crate::TICK);
        run(&mut w, 1.0);
        assert!(w.buildings[2].supply.zone.is_some());
        w.rules.supply_rules.under_siege = false;
        run(&mut w, 1.0);
        assert!(w.buildings[2].supply.zone.is_none());
    }

    #[test]
    fn buildings_that_need_supply_but_give_none_go_by_their_ground() {
        let mut w = chain();
        let economy = data::Economy {
            supply_required: true,
            ..data::Economy::default()
        };
        w.rules.economies.insert(Id::from("works"), economy);
        let works = |id, at| building_of("works", id, 1, at);
        w.add_buildings(&[works(8, [20.0, 80.0]), works(9, [20.0, 30.0])]);
        let far = w.buildings.len() - 2;
        run(&mut w, 1.0);
        assert!(w.out_of_supply(far));
        assert!(!w.out_of_supply(far + 1));
    }

    #[test]
    fn relays_dont_keep_each_other_going() {
        let mut w = chain();
        w.buildings.pop();
        run(&mut w, 2.0);
        assert!(w.out_of_supply(0) && w.out_of_supply(1));
        assert!(!w.supplied(1, [34.0, 20.0]));
    }

    #[test]
    fn captured_relays_connect_on_their_new_side() {
        let mut w = chain();
        w.tick();
        w.change_hands(1, 2);
        w.tick();
        // Player 2 has no source, and player 1's far depot has lost its
        // link by its next look.
        assert!(w.out_of_supply(1));
        run(&mut w, 1.0);
        assert!(!w.buildings[0].supply.connected);
        assert!(!w.supplied(2, [34.0, 20.0]));
    }

    #[test]
    fn cities_supply_while_empty_or_their_side_outweighs_its_enemies_there() {
        let mut centre = city()[0].clone();
        centre.template = "centre".into();
        let mut w = siege(&[centre]);
        rate(&mut w, "soldier", 10.0);
        // Walking into its zone, not stopping to fight it.
        w.organizations[0].formations[0].aggressive = false;
        w.rules
            .supplies
            .insert(Id::from("centre"), supply(20.0, false, 0.0));
        // Nobody's there.
        run(&mut w, 1.0);
        assert!(w.supplied(2, [40.0, 20.0]));
        let to = |w: &mut World, x| {
            let to = [x, 10.0];
            move_to(w, 1, 0, to);
            run(w, 15.0);
        };
        to(&mut w, 30.0);
        assert_eq!(w.buildings[0].owner, 1);
        assert!(w.supplied(1, [40.0, 20.0]));
        // Left empty, it still supplies its new owner.
        to(&mut w, 10.0);
        assert!(w.supplied(1, [40.0, 20.0]));
    }

    #[test]
    fn a_city_is_contested_unless_its_side_outweighs_its_enemies() {
        let rifleman = || soldier(vec![rifle(12.0, 30.0)]);
        let w = battle(&[1, 2], vec![rifleman(), rifleman()], at_war());
        let mut centre = building(30, 1, [15.0, 15.0]);
        centre.zone = Some(15.0);
        let mut w = with_buildings(w, &[centre]);
        rate(&mut w, "soldier", 10.0);
        // Equal weights.
        assert!(w.contested(0));
        w.units[1].health /= 2.0;
        assert!(!w.contested(0));
        w.units[0].health /= 4.0;
        assert!(w.contested(0));
    }

    #[test]
    fn a_city_only_an_ally_defends_isnt_contested() {
        let rifleman = || soldier(vec![rifle(12.0, 30.0)]);
        let men = vec![rifleman(), rifleman(), rifleman()];
        let w = battle(&[3, 2, 2], men, at_war());
        let mut centre = building(30, 1, [15.0, 15.0]);
        centre.zone = Some(15.0);
        let mut w = with_buildings(w, &[centre]);
        w.units[2].position = [14.0, 20.0];
        rate(&mut w, "soldier", 10.0);
        // Outweighed two to one, but it's the ally that is.
        w.occupy();
        assert_eq!(w.buildings[0].owner, 1);
        assert!(!w.contested(0));
        w.organizations[0].owner = 1;
        assert!(w.contested(0));
    }

    #[test]
    fn stronger_occupants_weigh_more() {
        let rifleman = || soldier(vec![rifle(12.0, 30.0)]);
        let w = battle(&[1, 2], vec![rifleman(), rifleman()], at_war());
        let mut centre = building(30, 1, [15.0, 15.0]);
        centre.zone = Some(15.0);
        let mut w = with_buildings(w, &[centre]);
        rate(&mut w, "soldier", 10.0);
        rate(&mut w, "veteran", 20.0);
        // The owner's man at full health against an enemy worth more.
        w.units[1].template = "veteran".into();
        assert!(w.contested(0));
        (w.units[0].template, w.units[1].template) = ("veteran".into(), "soldier".into());
        assert!(!w.contested(0));
        // Worth nothing, a thing doesn't count at all.
        w.rules.combat_profiles.clear();
        assert!(w.occupants(0, 15.0).is_empty());
    }

    #[test]
    fn relays_out_of_supply_earn_as_packed_and_hold_their_queues() {
        let mut w = economy();
        w.rules.packing.insert("depot".into(), packs());
        let mut depot = truck().unpacks.unwrap().building;
        (depot.id, depot.owner, depot.position) = (41, 1, [50.0, 50.0]);
        depot.obstacle.as_mut().unwrap().position = depot.position;
        depot.deploy = w.buildings[0].deploy;
        w.add_buildings(&[depot]);
        w.rules
            .supplies
            .insert(Id::from("depot"), supply(20.0, true, 2.0));
        let room = data::Economy {
            production: amounts(&[("building_limit_provided", 20.0)]),
            ..Default::default()
        };
        w.rules.economies.insert(Id::from("start_loc"), room);
        w.holdings.push((1, "start_loc".into()));
        recruits(&mut w, "depot", truck(), 1.0);
        let order = commission(1, "truck");
        w.apply(1, order).unwrap();
        run(&mut w, 3.0);
        // The truck's 12, not the depot's 25, on top of the HQ's 25; its
        // upkeep is the same.
        assert_eq!(w.building_ledger(1).production.get("money"), 12.0);
        assert_eq!(w.balance(1).limits[1].used, 2.0);
        assert_eq!(w.buildings[1].paused, Some(Pause::Supply));
        assert_eq!(w.buildings[1].progress, 0.0);
        let told = |n: &&Notice| {
            let why = Pause::Supply;
            matches!(n, Notice::Paused { building: 1, why: w, .. } if *w == why)
        };
        assert_eq!(w.notices.iter().filter(told).count(), 1);
        // The HQ's zone reaching it puts it back to work.
        w.rules
            .supplies
            .insert(Id::from("house"), supply(60.0, false, 0.0));
        w.buildings[0].supply = Supplying::default();
        run(&mut w, 3.0);
        assert_eq!(w.building_ledger(1).production.get("money"), 25.0);
        assert!(w.buildings[1].queue.is_empty());
        // What can't pack earns in full without supply unless it needs it.
        w.rules.packing.clear();
        w.rules.supplies.remove(&Id::from("house"));
        run(&mut w, 4.0);
        assert!(w.out_of_supply(1));
        assert_eq!(w.building_ledger(1).production.get("money"), 25.0);
        w.rules
            .economies
            .get_mut(&Id::from("depot"))
            .unwrap()
            .supply_required = true;
        assert_eq!(w.building_ledger(1).production.get("money"), 0.0);
    }

    #[test]
    fn organizations_in_supply_heal_and_fill_their_ranks_one_at_a_time() {
        let mut w = division();
        let [a, b, c] = w.organizations[1].units[..] else {
            panic!("three members");
        };
        w.units[a].health = 20.0;
        w.units[b].health = 20.0;
        w.units[c].die(0.0);
        // Detached, so out of supply though it's in the HQ's zone.
        run(&mut w, 2.0);
        assert!(!w.organizations[1].in_supply);
        assert_eq!(w.units[a].health, 20.0);
        w.apply(1, Command::Attach { organization: 1 }).unwrap();
        // Half its health a second: the leader first, then the next.
        run(&mut w, 1.0);
        assert!(w.organizations[1].in_supply);
        assert_eq!((w.units[a].health, w.units[b].health), (70.0, 20.0));
        run(&mut w, 1.0);
        assert_eq!((w.units[a].health, w.units[b].health), (100.0, 20.0));
        run(&mut w, 2.0);
        assert_eq!(w.units[b].health, 100.0);
        assert!(!w.units[c].alive());
        // Then the one lost, back in its place once built up in full.
        run(&mut w, 1.0);
        assert_eq!(w.organizations[1].replacing[2], 50.0);
        run(&mut w, 1.0);
        assert!(w.units[c].alive());
        assert_eq!(w.units[c].health, 100.0);
        assert_eq!(w.organizations[1].replacing[2], 0.0);
        let place = w.organizations[1].formations[0].offsets[2];
        let place = map::from_local(w.organizations[1].position, [0.0, 1.0], place);
        run(&mut w, 2.0);
        assert!(near(w.units[c].position, place));
        // Outside every zone it gets nothing.
        w.units[a].health = 20.0;
        for u in [a, b, c] {
            w.units[u].position = [70.0, 70.0];
        }
        run(&mut w, 2.0);
        assert!(!w.organizations[1].in_supply);
        assert_eq!(w.units[a].health, 20.0);
    }

    #[test]
    fn organizations_resupply_only_doing_what_lets_them() {
        let mut w = division();
        w.rules.resupplying = [("mind_bombard", false), ("mind_attacking", true)]
            .map(|(id, allowed)| (Id::from(id), allowed))
            .into();
        w.apply(1, Command::Attach { organization: 1 }).unwrap();
        let a = w.organizations[1].units[0];
        w.units[a].health = 20.0;
        w.organizations[1].task.bombarding = true;
        assert_eq!(w.activity(1), "mind_bombard");
        run(&mut w, 2.0);
        assert!(w.organizations[1].in_supply);
        assert_eq!(w.units[a].health, 20.0);
        // On its way to attack it may.
        w.organizations[1].task.bombarding = false;
        let to = w.organizations[1].position;
        let attack = Command::Attack {
            organization: 1,
            to: [to[0] + 5.0, to[1]],
            facing: None,
        };
        w.apply(1, attack).unwrap();
        run(&mut w, 1.0);
        assert_eq!(w.activity(1), "mind_attacking");
        assert!(w.organizations[1].in_supply);
        assert!(w.units[a].health > 20.0);
    }

    #[test]
    fn buildings_give_no_supply_but_earn_while_they_unpack() {
        let mut w = division();
        w.rules
            .supplies
            .insert(Id::from("depot"), supply(20.0, true, 30.0));
        let b = unpack_hq(&mut w);
        run(&mut w, 1.0);
        assert!(w.buildings[b].busy());
        assert!(w.buildings[b].supply.zone.is_none());
        // In the house's zone, at its own rate, not its truck's.
        assert_eq!(w.building_ledger(b).production.get("money"), 25.0);
        // Its zone comes the tick it's done, and goes with its stockpile
        // the tick it starts to pack.
        while w.buildings[b].busy() {
            assert!(w.buildings[b].supply.zone.is_none());
            w.tick();
        }
        w.tick();
        assert!(w.buildings[b].supply.zone.is_some());
        run(&mut w, 5.0);
        assert!(w.buildings[b].supply.stockpile > 0.0);
        w.buildings[b].packing = Some((w.time, w.time + 50.0 * crate::TICK));
        w.tick();
        assert!(w.buildings[b].supply.zone.is_none());
        assert_eq!(w.buildings[b].supply.stockpile, 0.0);
    }

    #[test]
    fn replacements_leave_a_building_by_its_deployment_point() {
        let mut w = division();
        // The house recruits its kind, within its reach, its deployment point
        // short of the member's place.
        w.rules
            .recruit_lists
            .insert(Id::from("house"), vec![Id::from("company")]);
        w.buildings[0].deploy = Some(DeployPoints {
            creation: [0.0, 0.0],
            deployment: [-6.0, -4.0],
        });
        let lost = w.organizations[1].units[2];
        let id = w.units[lost].id;
        w.units[lost].die(0.0);
        w.apply(1, Command::Attach { organization: 1 }).unwrap();
        while !w.units[lost].alive() {
            w.tick();
        }
        let b = &w.buildings[0];
        let out = deploy_point(b.position, b.facing, [-6.0, -4.0]);
        assert!(near(w.units[lost].position, b.position));
        // It walks out, as a recruit does, to the deployment point alone,
        // the building unloading meanwhile.
        assert_eq!(w.units[lost].course.path, vec![out]);
        assert!(w.units[lost].walking_out);
        assert_eq!(w.units[lost].walked_out_of, Some(w.buildings[0].id));
        let unloading = 38;
        let house = crate::targets::Thing::Building(0);
        assert!(w.in_trigger_state(house, unloading));
        // A new thing, not the dead one.
        assert_ne!(w.units[lost].id, id);
        // Only from there does it go to its place.
        run_until(&mut w, 30.0, |w| !w.units[lost].walking_out);
        assert!(w.units[lost].alive());
        let place = w.organizations[1].place_of(2);
        assert!(near(w.units[lost].position, out) && !near(out, place));
        assert_eq!(w.units[lost].course.goal, Some(place));
        run(&mut w, 1.0);
        assert!(!w.in_trigger_state(house, unloading));
    }

    #[test]
    fn a_replacement_walked_out_goes_after_its_regiment_on_the_move() {
        let mut w = division();
        w.rules
            .recruit_lists
            .insert(Id::from("house"), vec![Id::from("company")]);
        w.buildings[0].deploy = Some(DeployPoints {
            creation: [0.0, 0.0],
            deployment: [-6.0, -4.0],
        });
        let lost = w.organizations[1].units[2];
        w.units[lost].die(0.0);
        w.apply(1, Command::Attach { organization: 1 }).unwrap();
        let to = w.organizations[1].position;
        w.order_move(1, [to[0], to[1] + 40.0], None);
        while !w.units[lost].alive() {
            w.tick();
        }
        assert!(w.units[lost].walking_out);
        // The regiment going on its way doesn't cut its walk short.
        run_until(&mut w, 30.0, |w| !w.units[lost].walking_out);
        let b = &w.buildings[0];
        assert!(near(
            w.units[lost].position,
            deploy_point(b.position, b.facing, [-6.0, -4.0])
        ));
        assert!(w.underway(1));
        assert_eq!(w.units[lost].errand, Some(crate::astray::Errand::Rejoin));
    }

    #[test]
    fn replacements_come_from_the_nearest_recruiter_with_a_way_out_whatever_its_doing() {
        let mut w = division();
        let near = building_of("depot", 70, 1, [26.0, 24.0]);
        let mut far = building_of("depot", 71, 1, [26.0, 32.0]);
        far.deploy = Some(DeployPoints {
            creation: [0.0, 0.0],
            deployment: [-6.0, 0.0],
        });
        w.add_buildings(&[near, far]);
        let (near, far) = (w.buildings.len() - 2, w.buildings.len() - 1);
        assert_eq!(w.buildings[near].deploy, None);
        // The nearer has no way out, and the farther is busy unpacking.
        w.buildings[far].unpacking = Some((w.time, w.time + 50.0 * crate::TICK));
        assert_eq!(w.recruiter(1).map(|b| b.id), Some(71));
        w.buildings[near].deploy = w.buildings[far].deploy;
        assert_eq!(w.recruiter(1).map(|b| b.id), Some(70));
    }

    #[test]
    fn buildings_engage_only_what_their_weapons_target() {
        let mut w = division();
        w.buildings[0].owner = 2;
        w.buildings[0].noticed.push(Piece::Organization(1));
        assert!(!w.engaged_by(1));
        let member = w.organizations[1].units[0];
        // Any of its weapons, whatever the others aim at.
        w.buildings[0].aimed = vec![None, Some(Target::Unit(member))];
        assert!(w.engaged_by(1));
        // One that defends itself still fires while disabled.
        w.buildings[0].state = State::Disabled;
        assert!(!w.engaged_by(1));
        w.buildings[0].fighter.notice = Some(10.0);
        assert!(w.engaged_by(1));
    }

    #[test]
    fn a_bunker_stops_engaging_a_regiment_that_leaves_its_reach() {
        let mut bunker = building(20, 2, [10.0, 24.0]);
        bunker.fighter.weapons = vec![rifle(12.0, 10.0)];
        bunker.fighter.notice = Some(10.0);
        let mut w = siege(&[bunker]);
        w.units[0].fighter = Some(soldier(Vec::new()));
        w.tick();
        // Walking in wakes it.
        w.units[0].position = [10.0, 16.0];
        w.tick();
        assert!(w.engaged_by(0));
        // Nothing else in reach for it to pick, and it's still the one it
        // last fired on.
        w.units[0].position = [10.0, -20.0];
        w.tick();
        assert!(!w.engaged_by(0));
        assert_eq!(w.buildings[0].target, Some(Target::Unit(0)));
    }

    #[test]
    fn organizations_a_map_has_short_of_members_fill_up_too() {
        let mut w = division();
        let mut c = raised_company(&mut w, 1);
        c.renumber(80);
        c.members[2].lost = Some(50.0);
        c.place([24.0, 22.0], [0.0, 1.0]);
        let r = w.add_organization(&c);
        let lost = w.organizations[r].units[2];
        assert!(w.units[lost].awaited && !w.units[lost].alive());
        assert_eq!(w.organizations[r].replacing, [0.0, 0.0, 50.0]);
        // It joins its side as it comes, after all there already
        // (`selection#side-order`).
        let stamp = w.joined(w.units[lost].id);
        assert!(w.arrive(r, 2));
        assert!(w.joined(w.units[lost].id) > stamp);
    }

    #[test]
    fn a_replacement_comes_while_the_body_it_replaces_still_lies_there() {
        let mut w = division();
        let lost = w.organizations[1].units[2];
        let template = w.units[lost].template.clone();
        w.rules.remains.insert(template, [60.0, 5.0]);
        let (id, fell) = (w.units[lost].id, w.units[lost].position);
        w.units[lost].die(0.0);
        w.apply(1, Command::Attach { organization: 1 }).unwrap();
        while !w.units[w.organizations[1].units[2]].alive() {
            w.tick();
        }
        // The body stays dead where it fell, out of the regiment.
        let new = w.organizations[1].units[2];
        assert_ne!(new, lost);
        assert!(!w.units[lost].alive() && w.unit_on_map(lost));
        assert_eq!((w.units[lost].id, w.units[lost].position), (id, fell));
        assert_ne!(w.units[new].id, id);
    }

    #[test]
    fn a_replacement_with_no_building_near_takes_its_place_round_the_regiments_position() {
        let mut w = division();
        let lost = w.organizations[1].units[2];
        w.units[lost].die(0.0);
        // Its leader strayed from where the regiment stands.
        let leader = w.organizations[1].primary_unit().unwrap();
        w.units[leader].position[0] += 3.0;
        let at = [5.0, 5.0];
        put_organization(&mut w, 1, at);
        w.arrive(1, 2);
        let organization = &w.organizations[1];
        let place = map::from_local(at, organization.facing, organization.offset_of(2));
        let u = organization.units[2];
        assert!(
            near(w.units[u].position, place),
            "{:?}",
            w.units[u].position
        );
    }

    #[test]
    fn a_replacement_whose_place_is_on_closed_ground_appears_at_the_nearest_open_spot() {
        let mut w = division();
        let lost = w.organizations[1].units[2];
        w.units[lost].shape = Some(data::Shape::Circle { radius: 0.35 });
        w.units[lost].die(0.0);
        let at = [31.0, 11.0];
        put_organization(&mut w, 1, at);
        let organization = &w.organizations[1];
        let place = map::from_local(at, organization.facing, organization.offset_of(2));
        let under = map::Tile::at(place);
        w.pathing.close(under);
        assert!(w.arrive(1, 2));
        let u = w.organizations[1].units[2];
        assert!(w.units[u].alive());
        assert!(!near(w.units[u].position, place));
        assert!(w.stranded().is_empty(), "{:?}", w.units[u].position);
        // Clear of the tile at the third ring, straight out ahead.
        let ahead = [place[0], place[1] + 1.5];
        assert!(
            near(w.units[u].position, ahead),
            "{:?}",
            w.units[u].position
        );
    }

    #[test]
    fn a_replacement_with_no_room_round_its_place_waits_built_up() {
        let mut w = division();
        let lost = w.organizations[1].units[2];
        w.units[lost].shape = Some(data::Shape::Circle { radius: 0.35 });
        let template = w.units[lost].template.clone();
        w.rules.resupply_rates.insert(template, 1.0);
        w.units[lost].die(0.0);
        put_organization(&mut w, 1, [21.0, 21.0]);
        let open = w.pathing.clone();
        w.pathing = map::Pathing::uniform(w.pathing.side, map::Domain::Naval);
        let full = w.max_health(lost);
        w.replenish(1, 1.0);
        assert!(!w.units[w.organizations[1].units[2]].alive());
        assert!(w.organizations[1].replacing[2] >= full);
        w.pathing = open;
        w.replenish(1, 1.0);
        assert!(w.units[w.organizations[1].units[2]].alive());
        assert_eq!(w.organizations[1].replacing[2], 0.0);
    }

    #[test]
    fn a_replacement_waits_to_be_handed_a_target() {
        let mut w = division();
        let lost = w.organizations[1].units[2];
        w.units[lost].handed = Some(crate::Piece::Organization(0));
        w.units[lost].die(0.0);
        w.arrive(1, 2);
        assert_eq!(w.units[w.organizations[1].units[2]].handed, None);
    }

    #[test]
    fn organizations_keep_up_every_place_whoever_is_lost() {
        let mut w = division();
        let before = w.organization_ledger(1);
        let last = w.organizations[1].units[2];
        w.units[last].die(0.0);
        assert_eq!(w.organization_ledger(1), before);
        w.destroy(1);
        assert_eq!(w.organization_ledger(1), Ledger::default());
    }

    #[test]
    fn organizations_out_of_supply_wear_away_while_their_side_is_short() {
        let mut w = division();
        // Costs it can't meet, and no money.
        w.rules
            .economies
            .get_mut(&Id::from("house"))
            .unwrap()
            .upkeep = amounts(&[("money", 500.0)]);
        w.set_stockpile(1, 0.0);
        run(&mut w, 3.0);
        assert!(w.short(1).is_some());
        let a = w.organizations[1].units[0];
        let lost = 100.0 - w.units[a].health;
        // Two or three looks, each of 0.75 to 1.75 of a hundredth.
        assert!((1.5..=5.25).contains(&lost), "{lost}");
        // The HQ's truck, which uses no supply, is untouched.
        let truck = w.organizations[0].units[0];
        assert_eq!(w.units[truck].health, 100.0);
        // In supply it's spared, and resupplies the slower for the
        // shortage.
        w.apply(1, Command::Attach { organization: 1 }).unwrap();
        w.units[a].health = 10.0;
        run(&mut w, 1.0);
        let gained = w.units[a].health - 10.0;
        assert!(gained > 0.0 && gained < 50.0, "{gained}");
        // It kills in the end.
        w.apply(1, Command::Detach { organization: 1 }).unwrap();
        run(&mut w, 200.0);
        assert!(w.destroyed(1));
    }

    /// [`division`], whose HQ's truck is a lone unit that wears away out of
    /// supply, with its side short of its upkeep.
    fn short_with_a_lone_unit() -> (World, usize) {
        let mut w = division();
        let house = w.rules.economies.get_mut(&Id::from("house")).unwrap();
        house.upkeep = amounts(&[("money", 500.0)]);
        w.set_stockpile(1, 0.0);
        assert!(w.lone(0));
        let template = w.organizations[0].template.clone();
        w.rules.unit_shortfall_damage.insert(template, 0.05);
        w.rules.supply_rules.lone_units_wear = true;
        let u = w.organizations[0].units[0];
        (w, u)
    }

    #[test]
    fn lone_units_with_a_rate_wear_away_out_of_supply_while_their_side_is_short() {
        let (mut w, u) = short_with_a_lone_unit();
        w.buildings.iter_mut().for_each(|b| b.supply.zone = None);
        w.rules.supplies.clear();
        run(&mut w, 3.0);
        assert!(w.short(1).is_some());
        let lost = 100.0 - w.units[u].health;
        // Two or three looks, each of 0.75 to 1.75 of a twentieth.
        assert!((7.5..=26.25).contains(&lost), "{lost}");
        run(&mut w, 30.0);
        assert!(w.destroyed(0));
    }

    #[test]
    fn lone_units_with_a_rate_are_spared_in_supply_or_with_upkeep_paid() {
        let (mut w, u) = short_with_a_lone_unit();
        run(&mut w, 3.0);
        assert!(w.short(1).is_some() && w.supplied(1, w.units[u].position));
        assert_eq!(w.units[u].health, 100.0);

        let (mut w, u) = short_with_a_lone_unit();
        w.rules.supplies.clear();
        w.set_stockpile(1, 1000.0);
        run(&mut w, 3.0);
        assert!(w.short(1).is_none());
        assert_eq!(w.units[u].health, 100.0);

        let (mut w, u) = short_with_a_lone_unit();
        w.rules.supplies.clear();
        w.rules.supply_rules.lone_units_wear = false;
        run(&mut w, 3.0);
        assert!(w.short(1).is_some() && w.lone_out_of_supply(0));
        assert_eq!(w.units[u].health, 100.0);
    }

    #[test]
    fn lone_units_with_a_rate_hold_out_of_supply_whether_or_not_their_side_is_short() {
        let (mut w, u) = short_with_a_lone_unit();
        w.set_stockpile(1, 1000.0);
        let state = Id::from(crate::states::OUT_OF_SUPPLY);
        let holds = |w: &World| {
            let held = [w.unit_states(u), w.organization_states(0)];
            held.map(|s| s.contains(&state))
        };
        run(&mut w, 1.0);
        assert_eq!(holds(&w), [false, false]);
        w.rules.supplies.clear();
        w.buildings.iter_mut().for_each(|b| b.supply.zone = None);
        run(&mut w, 1.0);
        assert!(w.short(1).is_none());
        assert_eq!(holds(&w), [true, true]);
        // One with no rate isn't judged, and never holds it.
        w.rules.unit_shortfall_damage.clear();
        run(&mut w, 1.0);
        assert_eq!(holds(&w), [false, false]);
    }

    #[test]
    fn organizations_still_arriving_wear_away_while_their_side_is_short() {
        let mut w = division();
        w.rules
            .economies
            .get_mut(&Id::from("house"))
            .unwrap()
            .upkeep = amounts(&[("money", 500.0)]);
        w.set_stockpile(1, 0.0);
        w.organizations[1].arriving = true;
        run(&mut w, 3.0);
        let a = w.organizations[1].units[0];
        assert!(w.units[a].health < 100.0);
    }

    #[test]
    fn hqs_raise_what_they_have_places_for_as_leaders_alone() {
        let mut w = division();
        let b = unpacked_hq(&mut w);
        assert!(!w.buildings[b].busy());
        assert_eq!(w.hq_of(b), Some(50));
        w.buildings[b].deploy = w.buildings[0].deploy;
        let mut company = raised_company(&mut w, 1);
        company.primary = Some(1);
        for m in &mut company.members {
            m.template = "soldier".into();
            m.fighter = Some(soldier(Vec::new()));
        }
        recruits(&mut w, "depot", company.clone(), 1.0);
        let order = || commission(b, "company");
        // One place is the detached company's to take; the other's held
        // from the order on.
        w.apply(1, Command::Attach { organization: 1 }).unwrap();
        w.apply(1, order()).unwrap();
        assert_eq!(w.check(1, &order()), Err(Refused::Full));
        let paid = w.stockpile(1);
        assert_eq!(w.apply(1, order()), Err(Refused::Full));
        assert_eq!(w.stockpile(1), paid);
        run(&mut w, 1.5);
        let r = w.organizations.len() - 1;
        assert_eq!(w.organizations[r].hq, Some(50));
        let alive: Vec<bool> = (w.organizations[r].units.iter())
            .map(|&u| w.units[u].alive())
            .collect();
        assert_eq!(alive, [false, true, false]);
        // It costs its whole upkeep from the start, and fills up in supply.
        assert_eq!(w.organization_ledger(r), w.organization_ledger(1));
        run(&mut w, 6.0);
        assert!(w.organizations[r].units.iter().all(|&u| w.units[u].alive()));
    }

    #[test]
    fn bombardment_keeps_organizations_out_of_supply_a_while() {
        let mut w = supplied_division();
        w.add_buildings(&[building(30, 2, [60.0, 60.0])]);
        let gun = Target::Building(1);
        // A second from the hit, then until its next look.
        w.shell(Piece::Organization(1), gun, 4.0);
        run(&mut w, 1.0);
        assert!(!w.organizations[1].in_supply);
        run(&mut w, 1.0);
        assert!(w.organizations[1].in_supply && w.organizations[1].bombarded.is_empty());
        // What the shelled organization is doing plays no part.
        w.organizations[1].task.bombarding = true;
        w.shell(Piece::Organization(1), gun, 4.0);
        assert_eq!(w.organizations[1].bombarded[0].length, 1.0);
        w.organizations[1].task.bombarding = false;
        run(&mut w, 2.0);
        // One carrying out a bombard order when its first hit lands waits
        // out the weapon's recharge too, from each hit, and the shelled
        // organization doesn't resupply meanwhile.
        numbered_truck(&mut w, 70, 2, [60.0, 30.0]);
        let mortar = Target::Unit(w.organizations[2].units[0]);
        let a = w.organizations[1].units[0];
        w.units[a].health = 10.0;
        w.organizations[2].task.bombarding = true;
        w.shell(Piece::Organization(1), mortar, 4.0);
        run(&mut w, 3.0);
        w.organizations[2].task.bombarding = false;
        w.shell(Piece::Organization(1), mortar, 4.0);
        assert_eq!(w.organizations[1].bombarded[0].length, 5.0);
        run(&mut w, 4.0);
        assert!(!w.organizations[1].in_supply);
        run(&mut w, 2.0);
        assert!(w.organizations[1].in_supply);
        assert_eq!(w.units[a].health, 60.0);
        // What bombarded it is forgotten once it's gone.
        w.shell(Piece::Organization(1), gun, 4.0);
        w.buildings[1].state = State::Destroyed(w.time);
        run(&mut w, 1.0);
        assert!(w.organizations[1].in_supply);
    }

    #[test]
    fn a_hit_on_a_regiments_unpacked_hq_is_remembered_against_the_regiment() {
        let mut w = economy();
        let r = crate::testing::stored_hq(&mut w);
        w.add_buildings(&[building(30, 2, [60.0, 60.0])]);
        let gun = w.buildings.len() - 1;
        w.shell(Piece::Building(0), Target::Building(gun), 4.0);
        assert_eq!(w.organizations[r].bombarded.len(), 1);
        assert_eq!(w.organizations[r].bombarded[0].by, Piece::Building(gun));
        // Which alone doesn't put the building under siege.
        assert!(w.buildings[0].bombarded.is_empty() && w.buildings[0].besieged.is_none());
        assert_eq!(w.bombarders_of(0).len(), 1);
    }

    #[test]
    fn a_regiment_is_where_who_took_over_is() {
        let mut w = division();
        let leader = succeeded(&mut w);
        w.units[leader].position = [40.0, 41.0];
        assert_eq!(w.leader_position(1), [40.0, 41.0]);
        assert_eq!(w.saved_leader_position(1), [40.0, 41.0]);
        assert_eq!(w.leading(1), leader);
    }

    #[test]
    fn who_took_over_is_healed_first() {
        let mut w = supplied_division();
        let leader = succeeded(&mut w);
        let second = w.organizations[1].units[1];
        w.units[second].with = Some(true);
        let half = w.max_health(leader) / 2.0;
        for u in [second, leader] {
            w.units[u].health = half;
        }
        run(&mut w, 1.0);
        assert!(w.units[leader].health > half);
        assert_eq!(w.units[second].health, half);
    }

    #[test]
    fn members_are_judged_against_the_regiments_own_position() {
        let w = &mut supplied_division();
        let units = w.organizations[1].units.clone();
        let leader = units[w.organizations[1].primary.unwrap()];
        let member = *units.iter().find(|&&u| u != leader).unwrap();
        let [x, y] = w.units[leader].position;
        w.units[member].position = [x + 1.0, y];
        assert!(w.with_organization(member));
        // Its own position well behind on the march, he's beside the
        // leader but away from it.
        w.organizations[1].banner = crate::Banner::at([x, y + 30.0]);
        assert!(!w.with_organization(member));
        assert!(w.with_organization(leader));
    }

    #[test]
    fn members_are_judged_with_their_regiment_on_their_own_beats_and_as_they_stop() {
        let w = &mut supplied_division();
        let units = w.organizations[1].units.clone();
        let leader = units[w.organizations[1].primary.unwrap()];
        let member = *units.iter().find(|&&u| u != leader).unwrap();
        let home = w.units[member].position;
        assert!(w.judged_with(member));
        // Taken away, it counts as with it until its own next look.
        w.units[member].position = [home[0] + 60.0, home[1]];
        w.units[member].judged_with = Some(true);
        let beat = |w: &World| w.on_beat(member);
        while !beat(w) {
            assert!(w.judged_with(member));
            w.tick();
        }
        w.tick();
        assert!(!w.judged_with(member));
        // The leader always counts.
        w.units[leader].judged_with = Some(false);
        assert!(w.judged_with(leader));
        // Judged away, but in fact in, it counts the moment its move ends,
        // off its beat.
        let w = &mut supplied_division();
        while !beat(w) {
            w.tick();
        }
        w.tick();
        w.units[member].position = [home[0] + 0.5, home[1]];
        w.units[member].take(vec![home], true);
        w.units[member].judged_with = Some(false);
        while !w.units[member].course.path.is_empty() {
            assert!(!w.judged_with(member));
            w.tick();
        }
        assert!(w.judged_with(member));
    }

    #[test]
    fn bombardment_of_a_member_away_from_its_organization_doesnt_count_against_it() {
        let mut w = supplied_division();
        let mut gun = building(30, 2, [40.0, 14.0]);
        gun.fighter.notice = Some(30.0);
        gun.fighter.weapons = vec![Weapon {
            bombard: true,
            ..rifle(30.0, 10.0)
        }];
        w.add_buildings(&[gun]);
        // Its leader out of the gun's reach, the rest well away from him
        // and in it.
        let units = w.organizations[1].units.clone();
        let leader = units[w.organizations[1].primary.unwrap()];
        for &u in &units {
            w.units[u].position = match u == leader {
                true => [10.0, 90.0],
                false => [40.0, 30.0],
            };
            // Each looked at since, as a hit goes by its last look.
            w.judge_with(u, &mut Default::default());
        }
        w.tick();
        let hurt = |u: &&usize| w.units[**u].health == 90.0;
        assert_eq!(units.iter().filter(hurt).count(), 1);
        assert!(w.organizations[1].bombarded.is_empty());
    }

    #[test]
    fn only_bombardment_hits_count_and_they_draw_no_fire() {
        let shelled = |bombard: bool| {
            let mut w = supplied_division();
            let mut gun = building(30, 2, [40.0, 14.0]);
            gun.fighter.notice = Some(30.0);
            gun.fighter.weapons = vec![Weapon {
                bombard,
                ..rifle(30.0, 10.0)
            }];
            w.add_buildings(&[gun]);
            w.organizations[1].operational_range = 34.0;
            // Armed, so it can answer fire.
            for u in w.organizations[1].units.clone() {
                let unit = &mut w.units[u];
                unit.fighter_mut().weapons = vec![rifle(12.0, 1.0)];
                unit.fired_ago = vec![f32::INFINITY];
            }
            w.tick();
            let hurt = |u: &&usize| w.units[**u].health == 90.0;
            assert_eq!(w.organizations[1].units.iter().filter(hurt).count(), 1);
            (
                w.organizations[1].bombarded.clone(),
                w.organizations[1].engaged.clone(),
            )
        };
        let (bombarded, engaged) = shelled(true);
        assert_eq!(bombarded.len(), 1);
        assert_eq!(bombarded[0].by, Piece::Building(1));
        assert!(engaged.is_empty());
        let (bombarded, engaged) = shelled(false);
        assert!(bombarded.is_empty());
        assert_eq!(engaged, [Piece::Building(1)]);
        // A building that picks its own shots makes ordinary hits.
        let mut w = supplied_division();
        let mut gun = building(30, 2, [40.0, 14.0]);
        gun.fighter.weapons = vec![Weapon {
            bombard: true,
            ..rifle(30.0, 10.0)
        }];
        w.add_buildings(&[gun]);
        w.tick();
        assert!(w.organizations[1].bombarded.is_empty());
    }

    #[test]
    fn technologies_and_properties_change_supply_ranges() {
        let mut w = supplied_division();
        w.rules
            .supply_effects
            .insert(Id::from("logistics"), effect(5.0, 0.0, false, &[]));
        w.rules
            .supply_effects
            .insert(Id::from("sabotage"), effect(-100.0, 0.0, false, &[]));
        // 30 reaches 14 tiles straight out and 35 reaches 17.
        let far = [20.0 + 2.0 * 16.0, 20.0];
        assert_eq!(w.supply_range(0), Some(30.0));
        assert!(!w.supplied(1, far));
        w.grant(1, Id::from("logistics"));
        w.grant(2, Id::from("sabotage"));
        run(&mut w, 1.0);
        assert_eq!(w.supply_range(0), Some(35.0));
        assert!(w.supplied(1, far));
        // Below nothing it gives none, for as long as that lasts.
        w.give(Piece::Building(0), Id::from("sabotage"), 3.0);
        run(&mut w, 1.0);
        assert_eq!(w.supply_range(0), Some(-65.0));
        assert!(w.buildings[0].supply.zone.is_none());
        run(&mut w, 1.0);
        assert!(!w.organizations[1].in_supply);
        run(&mut w, 2.0);
        assert!(w.supplied(1, far) && w.buildings[0].properties.is_empty());
    }

    #[test]
    fn technologies_and_properties_change_how_fast_organizations_resupply() {
        let mut w = supplied_division();
        w.rules.supply_effects.insert(
            Id::from("foraging"),
            effect(0.0, 0.25, false, &["org_unit"]),
        );
        w.rules
            .supply_effects
            .insert(Id::from("rations"), effect(0.0, 0.25, false, &[]));
        w.rules
            .supply_effects
            .insert(Id::from("famine"), effect(0.0, -3.0, false, &[]));
        // Only on those with the properties a technology needs.
        w.grant(1, Id::from("foraging"));
        assert_eq!(w.resupply_multiplier(1), 1.0);
        w.rules
            .kinds
            .insert(Id::from("company"), kind(&["org_unit"]));
        assert_eq!(w.resupply_multiplier(1), 1.25);
        // They add up, for its members' healing too, on half their health
        // a second.
        w.give(Piece::Organization(1), Id::from("rations"), 1.0);
        assert_eq!(w.resupply_multiplier(1), 1.5);
        let a = w.organizations[1].units[0];
        assert_eq!(w.healing_multiplier(a), 1.5);
        w.units[a].health = 10.0;
        run(&mut w, 1.0);
        assert_eq!(w.units[a].health, 85.0);
        // A property goes at its holder's first look after its time's up.
        assert_eq!(w.resupply_multiplier(1), 1.5);
        run(&mut w, 1.0);
        assert_eq!(w.resupply_multiplier(1), 1.25);
        // But never to less than the least a multiplier can be.
        w.give(Piece::Organization(1), Id::from("famine"), 5.0);
        assert_eq!(w.resupply_multiplier(1), 0.05);
    }

    /// The health a hurt member gains and what a lost one's replacement
    /// builds up by, each in a second.
    fn healed_and_built(w: &mut World) -> (f32, f32) {
        let [_, b, c] = w.organizations[1].units[..] else {
            panic!("three members");
        };
        w.units[b].health = 10.0;
        run(w, 1.0);
        let healed = w.units[b].health - 10.0;
        w.units[b].health = 100.0;
        w.units[c].die(w.time);
        run(w, 1.0);
        (healed, w.organizations[1].replacing[2])
    }

    #[test]
    fn technologies_needing_what_a_regiment_lists_reach_the_members_it_hands_it_to() {
        let mut w = supplied_division();
        (w.rules.kinds).insert(Id::from("company"), kind(&["org_unit"]));
        (w.rules.supply_effects).insert(
            Id::from("foraging"),
            effect(0.0, 0.25, false, &["org_unit"]),
        );
        w.grant(1, Id::from("foraging"));
        assert_eq!(healed_and_built(&mut w), (62.5, 62.5));
        // The regiment's copy and its side's count once.
        let a = w.organizations[1].units[0];
        w.give(Piece::Organization(1), Id::from("foraging"), 30.0);
        assert_eq!(w.healing_multiplier(a), 1.25);
        w.organizations[1].properties.clear();
        // One it keeps from its members doesn't reach them.
        w.rules.kept_from_members.insert(Id::from("org_unit"));
        assert_eq!(w.healing_multiplier(a), 1.0);
        assert_eq!(w.resupply_multiplier(1), 1.25);
    }

    #[test]
    fn resupply_operations_speed_up_healing_and_replacements() {
        let mut w = supplied_division();
        (w.rules.supply_effects).insert(Id::from("resupplied"), effect(0.0, 0.25, false, &[]));
        w.give(Piece::Organization(1), Id::from("resupplied"), 30.0);
        assert_eq!(healed_and_built(&mut w), (62.5, 62.5));
    }

    #[test]
    fn what_a_regiment_hands_down_speeds_up_healing_only_of_the_kind_it_needs() {
        let mut w = supplied_division();
        let [a, b, _] = w.organizations[1].units[..] else {
            panic!("three members");
        };
        w.units[a].template = "tank".into();
        w.rules.kinds.insert("tank".into(), kind(&["tank"]));
        (w.rules.supply_effects).insert("repairs".into(), effect(0.0, 0.25, false, &["tank"]));
        w.give(Piece::Organization(1), Id::from("repairs"), 30.0);
        let healing = |w: &World| (w.healing_multiplier(a), w.healing_multiplier(b));
        assert_eq!(healing(&w), (1.25, 1.0));
        // A technology reaches the same ones, and counts once with it.
        w.grant(1, Id::from("repairs"));
        assert_eq!(healing(&w), (1.25, 1.0));
        w.organizations[1].properties.clear();
        assert_eq!(healing(&w), (1.25, 1.0));
    }

    #[test]
    fn resupply_operations_work_on_the_nearest_friends_of_their_class() {
        let (mut w, resupply) = resupplied();
        let given = |w: &World| -> Vec<bool> {
            let has = |r: &Organization| !r.properties.is_empty();
            w.organizations.iter().map(has).collect()
        };
        assert_eq!(
            w.operate(1, &Id::from("retreat"), [26.0, 21.0], None),
            Err(Refused::Unable)
        );
        // Not on what's out of reach, to the edge of its soft shape, nor
        // for an enemy.
        w.operate(1, &resupply, [26.0, 44.5], None).unwrap();
        w.operate(2, &resupply, [26.0, 21.0], None).unwrap();
        assert_eq!(given(&w), [false, false, false]);
        // The HQ's truck is nearest but no infantry, and it only works on
        // so many. An ally's works as one's own.
        w.operate(3, &resupply, [26.0, 44.0], None).unwrap();
        assert_eq!(given(&w), [false, false, true]);
        // One that still has it gets no more of it, but takes a place.
        run(&mut w, 1.0);
        let held = w.organizations[2].properties.clone();
        w.operate(1, &resupply, [29.0, 28.0], None).unwrap();
        assert_eq!(given(&w), [false, false, true]);
        assert_eq!(w.organizations[2].properties, held);
        w.operate(1, &resupply, [26.0, 21.0], None).unwrap();
        assert_eq!(given(&w), [false, true, true]);
    }

    #[test]
    fn a_click_gives_an_operation_on_what_it_works_on_or_the_ground() {
        let (mut w, resupply) = resupplied();
        let ops = |id: &str| vec![crate::SpecialOp::new(Id::from(id), 0.0, 0.0)];
        w.lead(1, 0.0, None, ops(resupply.as_str()));
        w.lead(2, 0.0, None, ops(resupply.as_str()));
        let infantry = Some(Piece::Organization(1));
        let at = [5.0, 5.0];
        assert_eq!(
            w.operation_aim(1, 0, infantry, at),
            Some(w.leader_position(1))
        );
        // What it doesn't work on, an enemy's or what's not infantry, lets
        // the click through to the ground.
        assert_eq!(w.operation_aim(2, 0, infantry, at), Some(at));
        assert_eq!(
            w.operation_aim(1, 0, Some(Piece::Organization(0)), at),
            Some(at)
        );
        // On the ground, where it has an area.
        assert_eq!(w.operation_aim(1, 0, None, at), Some(at));
        assert_eq!(w.operation_aim(1, 1, None, at), None);
    }

    #[test]
    fn resupply_operations_stand_in_for_an_hq_and_a_zone_for_a_while() {
        let (mut w, resupply) = resupplied();
        let a = w.organizations[1].units[0];
        w.units[a].health = 10.0;
        run(&mut w, 1.0);
        assert!(!w.organizations[1].in_supply);
        // Detached, it resupplies, and a quarter faster.
        w.operate(1, &resupply, [26.0, 21.0], None).unwrap();
        run(&mut w, 1.0);
        assert!(w.organizations[1].in_supply && w.organizations[1].hq.is_none());
        assert_eq!(w.units[a].health, 72.5);
        // Outside every zone too, unless its side can't pay its upkeep.
        for u in w.organizations[1].units.clone() {
            w.units[u].position = [70.0, 70.0];
        }
        run(&mut w, 1.0);
        assert!(w.organizations[1].in_supply);
        w.rules
            .economies
            .get_mut(&Id::from("house"))
            .unwrap()
            .upkeep = amounts(&[("money", 500.0)]);
        w.set_stockpile(1, 0.0);
        run(&mut w, 2.0);
        assert!(w.short(1).is_some() && !w.organizations[1].in_supply);
        // Once it's run out the organization's as it was.
        w.rules
            .economies
            .get_mut(&Id::from("house"))
            .unwrap()
            .upkeep = amounts(&[]);
        for u in w.organizations[1].units.clone() {
            w.units[u].position = [26.0, 20.0];
        }
        run(&mut w, 2.0);
        assert!(w.organizations[1].in_supply);
        run(&mut w, 5.0);
        assert!(!w.organizations[1].in_supply && w.organizations[1].properties.is_empty());
    }

    #[test]
    fn supply_drops_supply_their_side_until_they_decay() {
        let mut w = supplied_division();
        let mut provisions = building_of("provisions", 0, 0, [0.0, 0.0]);
        provisions.fighter.destructible = true;
        w.rules.drops.insert(Id::from("provisions"), provisions);
        w.rules
            .supplies
            .insert(Id::from("provisions"), supply(10.0, false, 0.0));
        w.rules.decays.insert(Id::from("provisions"), 10.0);
        let drop = Id::from("drop");
        let dropped = crate::testing::summoning("provisions");
        w.rules.operations.insert(drop.clone(), dropped);
        w.rules
            .operations
            .insert(Id::from("airlift"), crate::testing::summoning("tank"));
        assert_eq!(
            w.operate(1, &Id::from("airlift"), [64.0, 64.0], None),
            Err(Refused::Unable)
        );
        // Off the map there's no room, though all it took is spent.
        assert_eq!(w.operate(1, &drop, [64.0, 900.0], None), Ok(()));
        let failed = crate::Notice::SummonFailed {
            player: 1,
            template: Id::from("provisions"),
        };
        assert!(w.take_notices().contains(&failed));
        let built = w.buildings.len();
        // A source of its side's and its allies' from its first look.
        w.operate(1, &drop, [64.0, 64.0], None).unwrap();
        let b = w.buildings.len() - 1;
        assert_eq!(b, built);
        assert_eq!(w.buildings[b].owner, 1);
        assert!(w.buildings[b].supply.zone.is_none());
        run(&mut w, 1.0);
        assert!(w.supplied(1, [64.0, 64.0]) && w.supplied(3, [64.0, 64.0]));
        assert!(!w.supplied(2, [64.0, 64.0]));
        for u in w.organizations[1].units.clone() {
            w.units[u].position = [62.0, 64.0];
        }
        run(&mut w, 1.0);
        assert!(w.organizations[1].in_supply);
        // Its zone follows it, as it does on the way down.
        assert!(!w.supplied(1, [44.0, 64.0]));
        w.buildings[b].position = [50.0, 64.0];
        run(&mut w, 1.0);
        assert!(w.supplied(1, [44.0, 64.0]) && !w.supplied(1, [64.0, 64.0]));
        // It loses 10 of its 100 a second from when it was dropped, then
        // goes, and its zone with it.
        run(&mut w, 7.0);
        assert_eq!(w.buildings[b].health, 10.0);
        while !matches!(w.buildings[b].state, State::Destroyed(_)) {
            assert!(w.supplied(1, [44.0, 64.0]));
            w.tick();
        }
        assert!(!w.supplied(1, [44.0, 64.0]));
    }

    #[test]
    fn a_flown_in_drop_is_marked_with_smoke_until_it_burns_out() {
        // `special-ops#smoke-grenade`
        let (mut w, drop) = dropping();
        let mut smoke = building_of("smoke", 0, 0, [0.0, 0.0]);
        smoke.fighter.destructible = true;
        smoke.obstacle = None;
        w.rules.markers.insert(drop.clone(), vec![smoke]);
        w.rules.decays.insert(Id::from("smoke"), 10.0);
        let built = w.buildings.len();
        w.operate(1, &drop, [64.0, 64.0], None).unwrap();
        // There at once, though the crate is still on its way.
        assert_eq!(w.buildings.len(), built + 1);
        let smoke = &w.buildings[built];
        assert_eq!((smoke.template.as_str(), smoke.owner), ("smoke", 1));
        assert_eq!(smoke.position, [64.0, 64.0]);
        run(&mut w, 11.0);
        assert!(matches!(w.buildings[built].state, State::Destroyed(_)));
    }

    /// A division whose side can drop a crate of provisions, flown in.
    fn dropping() -> (World, Id) {
        let mut w = supplied_division();
        let mut provisions = building_of("provisions", 0, 0, [0.0, 0.0]);
        provisions.fighter.destructible = true;
        w.rules.drops.insert(Id::from("provisions"), provisions);
        w.rules
            .supplies
            .insert(Id::from("provisions"), supply(10.0, false, 0.0));
        let drop = Id::from("drop");
        let dropped = crate::testing::summoning("provisions");
        w.rules.operations.insert(drop.clone(), dropped);
        w.rules.airlifts.insert(Id::from("provisions"), airlift());
        // Its drag cancels any lead, so it comes straight down.
        let fall = data::Fall {
            height: 2.0,
            drag: 10.0,
        };
        w.rules.falls.insert(Id::from("provisions"), fall);
        (w, drop)
    }

    #[test]
    fn a_drop_clicked_on_a_regiment_goes_to_the_ground_but_on_a_building_to_it() {
        let (mut w, drop) = dropping();
        let op = crate::SpecialOp::new(drop.clone(), 0.0, 0.0);
        w.lead(1, 0.0, None, vec![op]);
        // As one with no targets of its own is read.
        let anything = data::Targets {
            required: vec![Id::from("body")],
            excluded: vec![Id::from("invulnerable")],
        };
        w.rules.operation_targets.insert(drop, anything);
        let at = [5.0, 5.0];
        for r in 0..w.organizations.len() {
            w.organizations[r].template = Id::from("regiment");
            assert!(!w.lone(r));
            let on = Some(Piece::Organization(r));
            assert_eq!(w.operation_catches(1, 0, on), None);
            assert_eq!(w.operation_aim(1, 0, on, at), Some(at));
        }
        let building = Some(Piece::Building(0));
        let there = Some(w.buildings[0].position);
        assert_eq!(w.operation_catches(1, 0, building), building);
        assert_eq!(w.operation_aim(1, 0, building, at), there);
        // An unpacked HQ's regiment counts as its building.
        w.organizations[0].unpacked_into = Some(0);
        let on = Some(Piece::Organization(0));
        assert_eq!(w.operation_catches(1, 0, on), building);
        assert_eq!(w.operation_aim(1, 0, on, at), there);
        // A unit in no regiment is a thing with health itself.
        w.organizations[1].units.truncate(1);
        let u = w.organizations[1].units[0];
        w.organizations[1].template = w.units[u].template.clone();
        let lone = Some(Piece::Organization(1));
        assert_eq!(w.operation_catches(1, 0, lone), lone);
        w.buildings[0].fighter.flags.push(Id::from("invulnerable"));
        assert_eq!(w.operation_catches(1, 0, building), None);
    }

    #[test]
    fn a_trigger_flies_a_crate_in_without_its_name() {
        let (mut w, _) = dropping();
        let built = w.buildings.len();
        let provisions = Id::from("provisions");
        assert!(w.fly_in_named(1, &provisions, [5.0, 5.0], [64.0, 80.0], "Rations"));
        run_until(&mut w, 60.0, |w| w.buildings.len() > built);
        // Only a regiment takes the name it's brought under.
        assert!(w.triggers.names.is_empty());
        assert_eq!(w.buildings[built].owner, 1);
    }

    #[test]
    fn supply_drops_are_flown_in_and_supply_on_the_way_down() {
        let (mut w, drop) = dropping();
        let (built, aimed) = (w.buildings.len(), [64.0, 80.0]);
        let at = w.drop_spot(&Id::from("provisions"), aimed).unwrap();
        w.operate(1, &drop, aimed, None).unwrap();
        // Sent to the clear spot, with nothing on the map till it's let go.
        assert_eq!(w.deliveries.len(), 1);
        assert_eq!(w.deliveries[0].target, at);
        assert_eq!(w.buildings.len(), built);
        let mut ticks = 0;
        while w.buildings.len() == built {
            w.tick();
            ticks += 1;
            assert!(ticks < 2000, "never let go");
        }
        let b = built;
        assert_eq!(w.buildings[b].owner, 1);
        assert!(w.buildings[b].descent.is_some() && w.buildings[b].obstacle.is_none());
        // It gives supply in the air.
        run(&mut w, 1.0);
        assert!(w.buildings[b].descent.is_some());
        assert!(w.supplied(1, at));
        while w.buildings[b].descent.is_some() {
            w.tick();
        }
        // Down where it was sent, in the way from then on.
        assert!(crate::distance(w.buildings[b].position, at) < 0.01);
        let o = w.buildings[b].obstacle.as_ref().unwrap();
        assert_eq!(o.position, w.buildings[b].position);
        assert!(!w.buildings[b].gone());
    }

    #[test]
    fn supply_drops_land_clear_of_units_standing_where_theyre_sent() {
        let (mut w, drop) = dropping();
        let (built, aimed) = (w.buildings.len(), [64.0, 80.0]);
        let at = w.drop_spot(&Id::from("provisions"), aimed).unwrap();
        w.operate(1, &drop, aimed, None).unwrap();
        while w.buildings.len() == built {
            w.tick();
        }
        // A man walks under it on its way down.
        let u = w.organizations[1].units[0];
        w.units[u].shape = Some(Shape::Circle { radius: 1.0 });
        w.units[u].position = at;
        while w.buildings[built].descent.is_some() {
            w.units[u].position = at;
            w.tick();
        }
        assert!(crate::distance(w.buildings[built].position, at) >= 1.0);
        assert!(!w.buildings[built].gone());
    }

    #[test]
    fn supply_drops_destroyed_on_the_way_down_land_and_lie_there() {
        // `combat#remains-timer-start`
        let (mut w, drop) = dropping();
        w.rules.remains.insert("provisions".into(), [1.0, 1.0]);
        let (built, aimed) = (w.buildings.len(), [64.0, 80.0]);
        let at = w.drop_spot(&Id::from("provisions"), aimed).unwrap();
        w.operate(1, &drop, aimed, None).unwrap();
        while w.buildings.len() == built {
            w.tick();
        }
        w.tick();
        w.remove(built, crate::State::Destroyed(w.time));
        // Still on its way down, with its remains yet to start.
        while w.buildings[built].descent.is_some() {
            assert!(w.building_on_map(built) && w.building_remains(built).is_none());
            w.tick();
        }
        let building = &w.buildings[built];
        let landed = building.landed.expect("landed");
        assert!(crate::distance(building.position, at) < 0.01 && building.obstacle.is_none());
        let remains = w.building_remains(built).expect("down");
        assert_eq!(remains.sinking, landed + 1.0);
    }

    #[test]
    fn supply_drops_with_no_room_to_land_are_lost() {
        let (mut w, drop) = dropping();
        let built = w.buildings.len();
        w.operate(1, &drop, [64.0, 80.0], None).unwrap();
        while w.buildings.len() == built {
            w.tick();
        }
        // Nowhere to come down by the time it's let go.
        let side = w.pathing.side;
        w.pathing = Pathing::uniform(side, Domain::Naval);
        while w.buildings[built].descent.is_some() {
            w.tick();
        }
        assert!(w.buildings[built].gone());
        let failed = |n: &crate::Notice| matches!(n, crate::Notice::SummonFailed { .. });
        assert!(!w.take_notices().iter().any(failed));
        run(&mut w, 1.0);
        assert!(!w.supplied(1, [64.0, 80.0]));
    }

    #[test]
    fn organizations_in_supply_regain_more_morale() {
        let mut w = division();
        run(&mut w, 1.0);
        assert_eq!(w.morale_bonus(1), 0.0);
        w.apply(1, Command::Attach { organization: 1 }).unwrap();
        run(&mut w, 1.0);
        assert_eq!(w.morale_bonus(1), w.rules.supply_rules.morale_bonus);
        assert!(w.morale_bonus(1) > 0.0);
    }
}
