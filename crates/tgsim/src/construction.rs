//! Organizations putting up buildings and repairing them: going to where a
//! building's to stand, starting its site, raising the site to a finished
//! building, mending what's damaged, and calling a site off.

use tgdata::{Id, Shape, Targets};
use tgmap::{Domain, Obstacle};

use crate::combat::{WAIT_SECONDS, recharged};
use crate::economy::money;
use crate::packing::unpack_facing;
use crate::targets::User;
use crate::triggers::Happening;
use crate::{
    Build, CONTACT, Mending, Notice, Order, Piece, Refused, State, Target, World, drifted,
    squared_distance, within,
};

/// How near full health counts as full, against rounding.
const FULL: f32 = 1e-3;

impl World {
    /// The templates the organization at `r` can build, from what its
    /// members list, each once: the first member's in its own order, and
    /// what each later one adds before those.
    pub fn buildable(&self, r: usize) -> Vec<Id> {
        let mut out: Vec<Id> = Vec::new();
        for u in self.survivors(r) {
            let listed = self.units[u].fighter.iter().flat_map(|f| &f.builds);
            let mut fresh: Vec<Id> = Vec::new();
            for t in listed {
                if !out.contains(t) && !fresh.contains(t) {
                    fresh.push(t.clone());
                }
            }
            fresh.append(&mut out);
            out = fresh;
        }
        out
    }

    /// Whether `player` may send `organization` to build one of `template`.
    /// Where isn't checked: aiming tests only the clicked place, and
    /// regiments sent along with it go to their own, which is tested when
    /// they arrive.
    pub(crate) fn may_build(
        &self,
        player: u32,
        organization: usize,
        template: &Id,
    ) -> Result<(), Refused> {
        self.may_command(player, organization)?;
        let offered = self.buildable(organization).contains(template);
        match offered && self.rules.buildable.contains_key(template) {
            true => Ok(()),
            false => Err(Refused::Unable),
        }
    }

    pub(crate) fn order_build(
        &mut self,
        organization: usize,
        template: Id,
        at: [f32; 2],
        facing: [f32; 2],
    ) {
        self.advance(organization, at, Order::Move, None, None);
        let facing = self.build_facing(&template, facing);
        self.organizations[organization].task.build = Some(Build {
            template,
            at,
            facing,
        });
    }

    /// Whether the unit at `u` can use one of its repairs on `t` now, as
    /// its side sees it, and if so which.
    fn repair_for(&self, u: usize, t: Target) -> Option<usize> {
        let repairs = self.units[u].fighter.as_ref()?.repairs.len();
        (0..repairs).find(|&i| self.repairs_with(u, i, t))
    }

    /// Whether the unit at `u`'s repair `i` works on `t` as its side sees
    /// it now.
    fn repairs_with(&self, u: usize, i: usize, t: Target) -> bool {
        let user = User {
            player: self.owner(Target::Unit(u)),
            thing: Some(Target::Unit(u)),
        };
        let repair = (self.units[u].fighter.as_ref()).and_then(|f| f.repairs.get(i));
        repair.is_some_and(|r| self.reaches(user, &r.targets, t))
    }

    /// Whether `t` is below its most health.
    pub(crate) fn damaged(&self, t: Target) -> bool {
        match t {
            Target::Unit(u) => {
                self.units[u].alive() && self.units[u].health < self.max_health(u) - FULL
            }
            Target::Building(b) => {
                !self.buildings[b].gone()
                    && self.buildings[b].health < self.building_max_health(b) - FULL
            }
        }
    }

    /// What of `piece` the organization at `r` works on: a building
    /// itself, or a regiment's damaged member nearest it that one of its
    /// members can repair; `None` with nothing its members can work on.
    pub(crate) fn mend_target(&self, r: usize, piece: Piece) -> Option<Target> {
        self.nearest_damaged(r, piece, |t| {
            self.survivors(r).any(|u| self.repair_for(u, t).is_some())
        })
    }

    /// The damaged thing of `piece` that's `wanted` nearest the
    /// organization at `r`.
    fn nearest_damaged(
        &self,
        r: usize,
        piece: Piece,
        wanted: impl Fn(Target) -> bool,
    ) -> Option<Target> {
        let here = self.centre(r);
        let d = |t| squared_distance(here, self.position(t));
        (self.targets_of(piece))
            .filter(|&t| self.damaged(t) && wanted(t))
            .min_by(|&a, &b| d(a).total_cmp(&d(b)))
    }

    /// Whether the unit at `u`'s target `t` is still there for it: to fire
    /// on, or, for a disabled building its organization is mending, to work
    /// on.
    pub(crate) fn still_there(&self, u: usize, t: Target) -> bool {
        let task = &self.organizations[self.units[u].organization].task;
        self.fighter(t).is_some()
            || matches!(t, Target::Building(b) if self.buildings[b].state == State::Disabled
                && task.mending == Some(Piece::Building(b)))
    }

    /// Whether the unit at `u` has any repairs, whatever they work on.
    fn repairer(&self, u: usize) -> bool {
        (self.units[u].fighter.as_ref()).is_some_and(|f| !f.repairs.is_empty())
    }

    /// Whether `t` is a kind of thing that's built and repaired.
    fn constructable(&self, player: u32, t: Target) -> bool {
        let user = User {
            player,
            thing: None,
        };
        let targets = Targets {
            required: vec![Id::from("constructable")],
            ..Default::default()
        };
        self.reaches(user, &targets, t)
    }

    /// Whether `player` may send `organization` to repair `piece`: any
    /// damaged thing that can be repaired but an enemy's, even if its
    /// members can't work on it as it stands
    /// ([commands#repair-targets], [construction#repair-neutral]).
    ///
    /// [commands#repair-targets]: ../../../docs/spec/commands.toml
    /// [construction#repair-neutral]: ../../../docs/spec/construction.toml
    pub(crate) fn may_repair(
        &self,
        player: u32,
        organization: usize,
        piece: Piece,
    ) -> Result<(), Refused> {
        self.may_command(player, organization)?;
        // A site is taken too, which a person's targeting won't pick but
        // a computer player's order can name, resuming it.
        let taken = piece != Piece::Organization(organization)
            && self.piece_exists(piece)
            && self.survivors(organization).any(|u| self.repairer(u))
            && !self.hostile(organization, piece)
            && self.targets_of(piece).any(|t| self.damaged(t))
            && (self.targets_of(piece)).any(|t| self.constructable(player, t));
        match taken {
            true => Ok(()),
            false => Err(Refused::Unable),
        }
    }

    pub(crate) fn order_repair(&mut self, organization: usize, piece: Piece) {
        let (to, _) = self.near(organization, piece);
        self.advance(organization, to, Order::Move, None, None);
        let task = &mut self.organizations[organization].task;
        (task.mending, task.at_work) = (Some(piece), false);
    }

    pub(crate) fn may_cancel_construction(
        &self,
        player: u32,
        building: usize,
    ) -> Result<(), Refused> {
        let b = self
            .buildings
            .get(building)
            .filter(|b| b.owner == player && !b.gone())
            .ok_or(Refused::NotYours)?;
        match b.constructing {
            true => Ok(()),
            false => Err(Refused::Unable),
        }
    }

    /// Takes a site off the map without its dying, refunding its
    /// template's whole cost.
    pub(crate) fn cancel_construction(
        &mut self,
        player: u32,
        building: usize,
    ) -> Result<(), Refused> {
        self.may_cancel_construction(player, building)?;
        let cost = self.site_cost(&self.buildings[building].template);
        self.refund(player, cost);
        self.remove(building, State::Sold(self.time));
        Ok(())
    }

    /// The way a building of `template` aimed to face `facing` is put up
    /// facing: the default way for one that can't be turned.
    pub fn build_facing(&self, template: &Id, facing: [f32; 2]) -> [f32; 2] {
        match self.rules.axis_locked.contains(template) {
            true => tgmap::UNPACKED_FACING,
            false => unpack_facing(facing),
        }
    }

    /// Where a placement preview of `building` stands for a pointer at
    /// `at`: on the tile grid for a tile-locked template.
    pub fn place_preview(&self, building: &tgmap::Building, at: [f32; 2]) -> [f32; 2] {
        match self.rules.tile_locked.contains(&building.template) {
            true => tgmap::snap_to_tiles(building.obstacle.as_ref().map(|o| o.shape), at),
            false => at,
        }
    }

    /// Whether `player` could put up a building of `template` at `at`
    /// facing `facing`: all of it on ground the side has explored, with
    /// room round it as far as the side can tell, the enemy units it sees
    /// there counting against it.
    pub fn room_to_build(
        &self,
        player: u32,
        template: &Id,
        at: [f32; 2],
        facing: [f32; 2],
    ) -> bool {
        let footprint = self.footprint(template, at, facing);
        let room = self.build_room(template, at, facing);
        (footprint.zip(room)).is_some_and(|(f, r)| self.room_in_sight(player, &f, &r, true))
    }

    /// Where a building of `template` put up at `at` facing `facing` would
    /// [stand](World::stood_at).
    fn footprint(&self, template: &Id, at: [f32; 2], facing: [f32; 2]) -> Option<Obstacle> {
        let site = self.rules.buildable.get(template)?;
        let shape = site.obstacle.as_ref().map(|o| o.shape);
        let at = self.stood_at(template, at);
        Some(crate::delivery::spot(at, unpack_facing(facing), shape))
    }

    /// The ground that must be clear for a building of `template` to go up
    /// at `at` facing `facing`: its blocking shape padded all round, so it
    /// keeps apart from what's near. One that blocks nothing needs only its
    /// point.
    fn build_room(&self, template: &Id, at: [f32; 2], facing: [f32; 2]) -> Option<Obstacle> {
        let mut room = self.footprint(template, at, facing)?;
        if room.shape != Shape::Point {
            room.shape = room.shape.padded(self.rules.building_padding);
            room.soft = room.shape;
        }
        Some(room)
    }

    /// The money putting up a building of `template` takes.
    pub fn site_cost(&self, template: &Id) -> f32 {
        self.economy_of(template)
            .cost
            .get(money(&self.rules.economy))
    }

    /// Moves on the organizations ordered to build or repair that aren't
    /// fighting: each starts its site once the place is within its control
    /// zone, and closes in on what it's working on, giving up once there's
    /// nothing left to do there. Its members do the work as they act.
    pub(crate) fn construct(&mut self) {
        for r in 0..self.organizations.len() {
            let organization = &self.organizations[r];
            if organization.task.build.is_none() && organization.task.mending.is_none() {
                continue;
            }
            if self.destroyed(r) || organization.routing() {
                let organization = &mut self.organizations[r];
                (organization.task.build, organization.task.mending) = (None, None);
                organization.task.at_work = false;
                continue;
            }
            if !organization.engaged.is_empty() {
                // It looks again once the fight's over, wherever that
                // leaves it.
                self.organizations[r].task.at_work = false;
                continue;
            }
            if let Some(build) = organization.task.build.clone() {
                self.close_on_site(r, build);
            } else if let Some(piece) = organization.task.mending
                && !self.closes_on_mend(r, piece)
            {
                let task = &mut self.organizations[r].task;
                (task.mending, task.at_work) = (None, false);
            }
        }
    }

    /// Has the organization at `r` start its site `build` once the place
    /// is within its control zone, giving up once it's got as near as it
    /// can short of it.
    fn close_on_site(&mut self, r: usize, build: Build) {
        if self.control_zone(r).holds(build.at) {
            self.start_site(r, build);
        } else if !self.underway(r) {
            self.organizations[r].task.build = None;
        }
    }

    /// Moves the organization at `r` in on `piece`, which it's mending,
    /// until it's [within reach](Self::within_work_reach) and in its
    /// control zone, stopping there; whether it still is
    /// ([construction#closing-in-reach]).
    ///
    /// [construction#closing-in-reach]: ../../../docs/spec/construction.toml
    fn closes_on_mend(&mut self, r: usize, piece: Piece) -> bool {
        if !self.still_mending(r, piece) {
            return false;
        }
        !self.on_beat(r) || self.close_on_work(r, piece)
    }

    /// Has the organization at `r` look at how near it is to `piece`,
    /// stopping once it's in reach or moving in on it; whether it's still
    /// mending it. Its members work only while a look last found it in
    /// reach: walking its control zone for each of them every step would
    /// cost too much.
    fn close_on_work(&mut self, r: usize, piece: Piece) -> bool {
        let zone = self.control_zone(r);
        let in_zone = self.targets_of(piece).any(|t| self.in_zone(&zone, t));
        let at_work = self.within_work_reach(r, piece) && in_zone;
        let was = std::mem::replace(&mut self.organizations[r].task.at_work, at_work);
        if at_work {
            // It stops as soon as it's in reach, short of where it was
            // headed. After that its members walking up to their work
            // aren't it on its way, so they aren't called back to their
            // places.
            if !was && self.underway(r) {
                let (here, facing) = (self.standing_point(r), self.organizations[r].facing);
                self.send(r, here, facing);
            }
            return true;
        }
        // What's still flying in goes where its delivery takes it.
        if self.flown(r) {
            return true;
        }
        let (here, there) = (self.organizations[r].banner.at, self.middle(piece));
        // Where it's headed is pulled back off a building's ground, so only
        // a regiment it's mending, which moves, is followed afresh.
        let building = matches!(piece, Piece::Building(_));
        if self.underway(r) && (building || !drifted(self.sent_to(r), there, here)) {
            return true;
        }
        // With no way there, or sent off and going nowhere, it can't get
        // any nearer.
        let leader = self.pacer_unit(r);
        if leader.is_some_and(|l| self.no_route(l, there)) {
            return false;
        }
        self.send_along(r, there);
        self.underway(r)
    }

    /// Whether the organization at `r`'s own position, trailing its
    /// leader, not its members' average, is within its reach of `piece`.
    fn within_work_reach(&self, r: usize, piece: Piece) -> bool {
        let here = self.organizations[r].banner.at;
        within(here, self.middle(piece), self.reach_of(r))
    }

    /// Whether the organization at `r` still has work on `piece`: it's
    /// there, something of it is damaged, and a finished building isn't
    /// repaired while its side is short of its upkeep. Whether its members
    /// can do the work doesn't matter: they stand by until they can
    /// ([construction#repair-ends]).
    ///
    /// [construction#repair-ends]: ../../../docs/spec/construction.toml
    fn still_mending(&self, r: usize, piece: Piece) -> bool {
        if self.left(piece) || !self.targets_of(piece).any(|t| self.damaged(t)) {
            return false;
        }
        let site = matches!(piece, Piece::Building(b) if self.buildings[b].constructing);
        site || self.short(self.organizations[r].owner).is_none()
    }

    /// Puts up the site of what the organization at `r` was sent to build,
    /// paying for it, and sets it to raising it; or tells its owner why it
    /// can't.
    fn start_site(&mut self, r: usize, build: Build) {
        self.organizations[r].task.build = None;
        let template = build.template;
        let lists =
            |u: &usize| (self.units[*u].fighter.iter()).any(|f| f.builds.contains(&template));
        if !self.survivors(r).any(|u| lists(&u)) {
            return;
        }
        let player = self.organizations[r].owner;
        // What the map bars is offered all the same, and refused silently.
        if self.barred(player, &template) {
            return;
        }
        let cost = self.site_cost(&template);
        if cost > self.stockpile(player) {
            self.notices.push(Notice::CannotAfford {
                player,
                organization: r,
                template,
            });
            return;
        }
        // Now everything there counts against it, seen or not, but of the
        // units only enemies' ([construction#room-retested]).
        let room = self.build_room(&template, build.at, build.facing);
        let enemies = self.unit_spots(|u| self.in_way_of(player, u));
        let clear = |room: &Obstacle| {
            self.clear(room) && self.pathing.room_for(room, Domain::Land, &enemies)
        };
        let site = (room.filter(clear)).and_then(|_| self.rules.buildable.get(&template).cloned());
        let Some(mut site) = site else {
            self.notices.push(Notice::NotBuilt {
                player,
                organization: r,
                template,
            });
            return;
        };
        site.id = self.take_ids(1);
        site.owner = player;
        site.health = 1.0 / site.fighter.health.max(1.0);
        self.set_down(&mut site, build.at, build.facing);
        if let Some(o) = &site.obstacle {
            self.clear_under(o);
        }
        let b = self.buildings.len();
        self.push_buildings(std::slice::from_ref(&site), true);
        self.buildings[b].constructing = true;
        self.empty_hangar(Target::Building(b));
        self.happen(Happening::Begun {
            player,
            template: template.clone(),
        });
        self.spend(player, cost);
        log::debug!(
            "{} {} started {template}",
            self.organizations[r].template,
            self.organizations[r].id
        );
        let site = Piece::Building(b);
        self.organizations[r].task.mending = Some(site);
        // It looks at once at how near it stands.
        if !self.close_on_work(r, site) {
            self.organizations[r].task.mending = None;
        }
    }

    /// Has the unit at `u`, with no enemy to take on, work on what its
    /// organization is raising or repairing once the organization's near
    /// it and the unit's with it: going within reach of it and using its
    /// repair on it each time that's recharged, or, with none for it, going
    /// up to it. On what none of its organization can work on, those that
    /// repair stand where they are instead. Returns whether it did.
    pub(crate) fn mend(&mut self, u: usize) -> bool {
        let r = self.units[u].organization;
        let organization = &self.organizations[r];
        let Some(piece) = organization
            .task
            .mending
            .filter(|_| organization.engaged.is_empty())
        else {
            return false;
        };
        if !organization.task.at_work || !self.with_organization(u) {
            return false;
        }
        // What he works on is his target too, but no fight.
        self.units[u].fired_in_fight = false;
        let workable = self.mend_target(r, piece);
        if workable.is_none() && self.repairer(u) {
            let unit = &mut self.units[u];
            unit.closing = None;
            unit.halt();
            return true;
        }
        let Some(t) = workable.or_else(|| self.nearest_damaged(r, piece, |_| true)) else {
            return false;
        };
        let s = Target::Unit(u);
        let Some(i) = self.repair_for(u, t) else {
            let unit = &mut self.units[u];
            unit.target = Some(t);
            unit.closing = Some(CONTACT);
            return true;
        };
        let repair = self.units[u]
            .fighter
            .as_ref()
            .expect("units that repair can fight")
            .repairs[i]
            .clone();
        if self.gap(s, t).is_some_and(|gap| gap > repair.range) {
            let unit = &mut self.units[u];
            unit.target = Some(t);
            unit.closing = Some(repair.range);
            return true;
        }
        let rate = self.fire_rate(s);
        let unit = &mut self.units[u];
        (unit.target, unit.closing) = (Some(t), None);
        // He stands to it, even if his regiment's halting would have him
        // back in his place.
        if unit.moving() {
            unit.halt();
        }
        let ago = unit.mended_ago[i];
        if !ago.is_infinite() && !recharged(ago, rate, repair.recharge) {
            unit.busy = self.time + WAIT_SECONDS;
            return true;
        }
        let now = self.time;
        unit.mend_started = Some((now, i));
        let at = self.position(t);
        let unit = &mut self.units[u];
        if let Some(to) = crate::heading(unit.position, at) {
            unit.facing = to;
        }
        let [key, _] = self.play_use(u, repair.animation.as_deref(), repair.lasts);
        self.units[u].mending = Some(Mending {
            repair: i,
            on: t,
            started: now,
            due: now + key,
        });
        self.carry_on_mending(u);
        true
    }

    /// Has the repair the unit at `u` is using, if its heal's yet to come,
    /// play on to its key point and heal there, if what it's on still
    /// wants it, however far off that is by then
    /// ([construction#heals-at-key-point]). Returns whether it's still
    /// using it.
    ///
    /// [construction#heals-at-key-point]: ../../../docs/spec/construction.toml
    pub(crate) fn carry_on_mending(&mut self, u: usize) -> bool {
        let Some(mending) = self.units[u].mending else {
            return false;
        };
        if self.time < mending.due {
            return true;
        }
        self.units[u].mending = None;
        let (i, t) = (mending.repair, mending.on);
        if self.damaged(t) && self.repairs_with(u, i, t) {
            let repairs = self.units[u].fighter.as_ref().map(|f| &f.repairs);
            let amount = repairs.map_or(0.0, |r| r[i].amount);
            let amount = (amount + self.boost(u).heal).max(0.0);
            let unit = &mut self.units[u];
            unit.mended_ago[i] = self.time - mending.started;
            unit.mended = Some((self.time, i));
            self.heal(t, amount, Some(Target::Unit(u)));
        }
        self.time < self.units[u].busy
    }

    /// Has `by`, or `t`'s own properties, add `amount` health to `t`, up to
    /// its most, finishing a site that reaches it and bringing a disabled
    /// building with enough back into use ([combat#disabled-recovery]).
    ///
    /// [combat#disabled-recovery]: ../../../docs/spec/combat.toml
    pub(crate) fn heal(&mut self, t: Target, amount: f32, by: Option<Target>) {
        // Only what lives and is short of its most gains anything to show.
        let gained = |living: bool, was: f32, now: f32| (living && was < now).then_some(now - was);
        match t {
            Target::Unit(u) => {
                let most = self.max_health(u);
                let unit = &mut self.units[u];
                let was = unit.health;
                unit.health = (was + amount).min(most);
                if let Some(gain) = gained(unit.alive(), was, unit.health) {
                    self.note_heal(t, gain, by);
                }
            }
            Target::Building(b) => {
                let most = self.building_max_health(b);
                let building = &mut self.buildings[b];
                let was = building.health;
                building.health = (was + amount).min(most);
                let enough = self.rules.restore_health * most;
                if building.state == State::Disabled && building.health >= enough - FULL {
                    building.state = State::Standing;
                }
                if let Some(gain) = gained(!building.gone(), was, building.health) {
                    self.note_heal(t, gain, by);
                }
                let building = &mut self.buildings[b];
                let full = building.health >= most - FULL;
                let player = building.owner;
                if full && building.constructing {
                    building.constructing = false;
                    let template = building.template.clone();
                    self.happen(Happening::Finished { player, template });
                    self.notices.push(Notice::Constructed {
                        player,
                        building: b,
                    });
                } else if full && was < most - FULL {
                    self.notices.push(Notice::Mended {
                        player,
                        building: b,
                    });
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::testing::*;

    use tgdata::{Id, Repair, Targets};
    use tgmap::Tile;

    use crate::{Build, Command, Notice, Piece, Refused, State, Target};

    fn ability(required: &[&str], excluded: &[&str]) -> Repair {
        let ids = |l: &[&str]| l.iter().map(|&f| Id::from(f)).collect();
        Repair {
            range: 1.0,
            recharge: 1.5,
            amount: 5.0,
            targets: Targets {
                required: ids(required),
                excluded: ids(excluded),
            },
            animation: None,
            sounds: Vec::new(),
            lasts: 0.0,
        }
    }

    /// Player 1's engineer at 10,10, with 500 money, who builds bunkers
    /// costing 100 that go up as [`building`]s of 100 health, and repairs.
    pub(crate) fn engineers() -> crate::World {
        let mut engineer = soldier(Vec::new());
        engineer.builds = vec![Id::from("bunker")];
        engineer.target = tgdata::Shape::Circle { radius: 1.0 };
        engineer.soft = engineer.target;
        engineer.repairs = vec![
            ability(
                &["constructable", "under_construction", "friend"],
                &["cannot_build"],
            ),
            ability(&["constructable", "friend"], &["under_construction"]),
        ];
        let mut w = battle(&[1, 2], vec![engineer, soldier(Vec::new())], at_war());
        w.units[1].position = [35.0, 35.0];
        put_organization(&mut w, 1, [35.0, 35.0]);
        w.rules.economy = tgdata::EconomyRules {
            resources: aa_resources(),
            stockpile_max: 99999.0,
            ..Default::default()
        };
        let bunker = tgdata::Economy {
            cost: amounts(&[("money", 100.0)]),
            ..Default::default()
        };
        w.rules.economies.insert(Id::from("bunker"), bunker);
        let mut site = building_of("bunker", 0, 0, [0.0, 0.0]);
        site.fighter.flags.push(Id::from("constructable"));
        w.rules.buildable.insert(Id::from("bunker"), site);
        w.set_stockpile(1, 500.0);
        w
    }

    fn build(at: [f32; 2]) -> Command {
        Command::Build {
            organization: 0,
            template: Id::from("bunker"),
            at,
            facing: [0.0, -1.0],
        }
    }

    #[test]
    fn a_tile_locked_buildings_preview_keeps_to_the_tiles() {
        // `construction#preview-snap`: the test building blocks 6 across,
        // three tiles, so stands on a tile centre.
        let mut w = siege(&[]);
        let house = building_of("house", 0, 0, [0.0, 0.0]);
        assert_eq!(w.place_preview(&house, [10.4, 11.9]), [10.4, 11.9]);
        w.rules.tile_locked.insert(Id::from("house"));
        assert_eq!(w.place_preview(&house, [10.4, 11.9]), [11.0, 11.0]);
    }

    #[test]
    fn regiments_offer_what_their_members_build_later_members_first() {
        let mut w = engineers();
        let mut second = w.units[0].clone();
        second.fighter_mut().builds = vec![Id::from("gun"), Id::from("bunker")];
        w.units.push(second);
        w.organizations[0].units = vec![0, 2];
        assert_eq!(w.buildable(0), [Id::from("gun"), Id::from("bunker")]);
        w.organizations[0].units = vec![2, 0];
        assert_eq!(w.buildable(0), [Id::from("gun"), Id::from("bunker")]);
        w.units[2].fighter_mut().builds = vec![Id::from("gun")];
        assert_eq!(w.buildable(0), [Id::from("bunker"), Id::from("gun")]);
        assert_eq!(w.check(1, &build([10.0, 20.0])), Ok(()));
        let wall = Command::Build {
            organization: 0,
            template: Id::from("wall"),
            at: [10.0, 20.0],
            facing: [0.0, -1.0],
        };
        assert_eq!(w.check(1, &wall), Err(Refused::Unable));
        assert_eq!(w.check(2, &build([10.0, 20.0])), Err(Refused::NotYours));
    }

    #[test]
    fn a_building_that_cant_be_turned_is_put_up_facing_the_default_way() {
        let mut w = engineers();
        let east = |w: &mut crate::World| {
            let order = Command::Build {
                organization: 0,
                template: Id::from("bunker"),
                at: [10.0, 20.0],
                facing: [1.0, 0.0],
            };
            w.apply(1, order).unwrap();
            w.organizations[0].task.build.as_ref().unwrap().facing
        };
        assert_eq!(east(&mut w), [1.0, 0.0]);
        w.rules.axis_locked.insert(Id::from("bunker"));
        assert_eq!(east(&mut w), tgmap::UNPACKED_FACING);
    }

    #[test]
    fn a_tile_locked_site_goes_up_on_the_half_tile_grid() {
        // `construction#room-retested`
        let mut w = engineers();
        w.rules.tile_locked.insert(Id::from("bunker"));
        w.apply(1, build([10.3, 19.6])).unwrap();
        run_until(&mut w, 20.0, |w| !w.buildings.is_empty());
        assert_eq!(w.buildings[0].position, [10.0, 20.0]);
    }

    /// Whether player 1 could aim a bunker at `at`.
    fn fits(w: &crate::World, at: [f32; 2]) -> bool {
        w.room_to_build(1, &Id::from("bunker"), at, [0.0, -1.0])
    }

    #[test]
    fn aiming_keeps_the_padding_clear_of_buildings_and_enemy_units() {
        let mut w = with_buildings(engineers(), &[building(9, 1, [20.0, 20.0])]);
        for u in &mut w.units {
            u.shape = Some(tgdata::Shape::Circle { radius: 0.5 });
        }
        assert!(!fits(&w, [20.0, 20.0]));
        // Its 6 by 6 clears the house's, but not with 2 all round.
        assert!(!fits(&w, [20.0, 27.0]));
        assert!(fits(&w, [20.0, 29.0]));
        // Nor onto the enemy soldier it sees, but onto its own engineer.
        assert!(!fits(&w, [35.0, 32.0]));
        assert!(fits(&w, [12.0, 10.0]));
        // Nor onto an ally's or a neutral's.
        for relation in [crate::Relation::Ally, crate::Relation::Neutral] {
            w.sides.players[0].relations[1] = relation;
            assert!(fits(&w, [35.0, 32.0]));
        }
    }

    #[test]
    fn orders_arent_refused_for_the_place_which_is_tested_on_arrival() {
        let mut w = with_buildings(engineers(), &[building(9, 1, [10.0, 20.0])]);
        assert!(!fits(&w, [10.0, 20.0]));
        w.apply(1, build([10.0, 20.0])).unwrap();
        run(&mut w, 1.0);
        assert_eq!(w.buildings.len(), 1);
        assert!(w.notices.contains(&Notice::NotBuilt {
            player: 1,
            organization: 0,
            template: Id::from("bunker"),
        }));
    }

    #[test]
    fn a_site_isnt_started_with_an_enemy_in_its_way_on_arrival() {
        let mut w = engineers();
        w.apply(1, build([10.0, 20.0])).unwrap();
        // Unseen, and standing still.
        let enemy = &mut w.units[1];
        (enemy.position, enemy.shape) = ([10.0, 18.0], Some(tgdata::Shape::Circle { radius: 0.5 }));
        put_organization(&mut w, 1, [10.0, 18.0]);
        run(&mut w, 1.0);
        assert!(w.buildings.is_empty());
        assert_eq!(w.organizations[0].task.build, None::<Build>);
        let told = Notice::NotBuilt {
            player: 1,
            organization: 0,
            template: Id::from("bunker"),
        };
        assert!(w.notices.contains(&told));
        assert_eq!(w.stockpile(1), 500.0);
    }

    #[test]
    fn the_builders_own_regiment_doesnt_stop_its_site() {
        let mut w = engineers();
        w.apply(1, build([10.0, 20.0])).unwrap();
        w.units[0].position = [10.0, 18.0];
        w.units[0].shape = Some(tgdata::Shape::Circle { radius: 0.5 });
        run(&mut w, 1.0);
        assert_eq!(w.buildings.len(), 1);
        assert!(w.buildings[0].constructing);
    }

    #[test]
    fn what_the_map_bars_is_dropped_silently_on_arrival() {
        let mut w = engineers();
        let side = w.sides.players.iter_mut().find(|p| p.id == 1).unwrap();
        side.barred = vec![Id::from("BUNKER")];
        // Still offered and ordered.
        assert_eq!(w.buildable(0), [Id::from("bunker")]);
        w.apply(1, build([10.0, 20.0])).unwrap();
        run(&mut w, 1.0);
        assert!(w.buildings.is_empty());
        assert_eq!(w.organizations[0].task.build, None::<Build>);
        let told = |n: &Notice| matches!(n, Notice::NotBuilt { .. } | Notice::CannotAfford { .. });
        assert!(!w.notices.iter().any(told));
        assert_eq!(w.stockpile(1), 500.0);
    }

    #[test]
    fn a_site_goes_up_once_its_place_is_in_reach_and_builders_raise_it() {
        let mut w = engineers();
        w.apply(1, build([10.0, 40.0])).unwrap();
        assert_eq!(w.stockpile(1), 500.0);
        run(&mut w, 1.0);
        // Out of its control range yet: it's walking there.
        assert_eq!(w.buildings.len(), 0);
        assert!(w.organizations[0].task.build.is_some());
        run_until(&mut w, 40.0, |w| !w.buildings.is_empty());
        let b = &w.buildings[0];
        assert!(b.constructing && b.owner == 1 && b.health < 6.0);
        assert!(near(b.position, [10.0, 40.0]));
        assert_eq!(w.stockpile(1), 400.0);
        assert_eq!(w.organizations[0].task.mending, Some(Piece::Building(0)));
        assert!(w.buildings[0].busy());
        // 99 health at 5 each time it looks again once recharged, after
        // walking up to it.
        run(&mut w, 45.0);
        let b = &w.buildings[0];
        assert!(!b.constructing && b.health == 100.0);
        assert!(w.notices.contains(&Notice::Constructed {
            player: 1,
            building: 0
        }));
        assert_eq!(w.organizations[0].task.mending, None);
    }

    #[test]
    fn engineers_get_in_reach_of_a_site_past_a_tree_where_they_were_headed() {
        let mut w = engineers();
        let body = tgdata::Shape::Circle { radius: 0.35 };
        let engineer = &mut w.units[0];
        (engineer.shape, engineer.position) = (Some(body), [10.0, 40.0]);
        put_organization(&mut w, 0, [10.0, 40.0]);
        // Standing a little inside its reach of the site, square in its way.
        let reach = w.reach_of(0);
        let tree = tgmap::Obstacle::new(
            [10.0, 20.0 + reach - 0.2],
            [0.0, 1.0],
            tgdata::Shape::Circle { radius: 1.0 },
        );
        w.scenery.push(tree);
        w.apply(1, build([10.0, 20.0])).unwrap();
        run_until(&mut w, 20.0, |w| !w.buildings.is_empty());
        run_until(&mut w, 30.0, |w| w.units[0].mended.is_some());
    }

    #[test]
    fn reach_for_work_is_from_the_regiments_own_position_not_its_members() {
        let mut w = engineers();
        let reach = w.reach_of(0);
        // The regiment's own position is just in reach of the site, about
        // where it would close in to; its engineer, and so its members'
        // average, stands beyond it, still inside its control zone.
        w.units[0].position = [10.0, 20.0 + reach + 2.0];
        put_organization(&mut w, 0, [10.0, 20.0 + reach - 0.05]);
        w.apply(1, build([10.0, 20.0])).unwrap();
        run_until(&mut w, 5.0, |w| !w.buildings.is_empty());
        run_until(&mut w, 20.0, |w| w.units[0].mended.is_some());
    }

    #[test]
    fn engineers_get_in_reach_of_a_site_past_a_tree_just_outside_it() {
        let mut w = engineers();
        let body = tgdata::Shape::Circle { radius: 0.35 };
        let engineer = &mut w.units[0];
        (engineer.shape, engineer.position) = (Some(body), [10.0, 40.0]);
        put_organization(&mut w, 0, [10.0, 40.0]);
        // Over where it heads for, its centre just outside its reach.
        let reach = w.reach_of(0);
        let at = [10.0, 20.0 + reach + 0.5];
        let tree = tgmap::Obstacle::new(at, [0.0, 1.0], tgdata::Shape::Circle { radius: 1.0 });
        w.scenery.push(tree);
        w.apply(1, build([10.0, 20.0])).unwrap();
        run_until(&mut w, 20.0, |w| !w.buildings.is_empty());
        run_until(&mut w, 30.0, |w| w.units[0].mended.is_some());
    }

    #[test]
    fn engineers_stop_in_reach_of_a_site_their_way_ends_beside() {
        let mut w = engineers();
        let site = w.rules.buildable.get_mut(&Id::from("bunker")).unwrap();
        let room = site.obstacle.as_mut().unwrap();
        (room.shape, room.soft) = (
            tgdata::Shape::Circle { radius: 2.0 },
            tgdata::Shape::Circle { radius: 2.1 },
        );
        site.fighter.target = tgdata::Shape::Circle { radius: 2.1 };
        site.fighter.soft = site.fighter.target;
        let engineer = &mut w.units[0];
        engineer.shape = Some(tgdata::Shape::Circle { radius: 0.5 });
        engineer.fighter_mut().target = tgdata::Shape::Circle { radius: 0.5 };
        engineer.fighter_mut().soft = tgdata::Shape::Circle { radius: 0.5 };
        // From the north-east, its way ends at the middle of the open
        // tile beside the site, short of the site's own position.
        engineer.position = [11.4, 28.0];
        put_organization(&mut w, 0, [11.4, 28.0]);
        w.apply(1, build([10.0, 20.0])).unwrap();
        run_until(&mut w, 10.0, |w| !w.buildings.is_empty());
        run_until(&mut w, 10.0, |w| w.units[0].mended.is_some());
        // He stopped on the step that brought his centre within 3.6 of
        // the site's.
        let apart = crate::distance(w.units[0].position, [10.0, 20.0]);
        assert!(apart <= 3.6 && apart > 3.4, "{apart}");
    }

    #[test]
    fn an_engineers_way_to_a_site_runs_onto_it_and_ends_at_its_centre() {
        let mut w = engineers();
        w.units[0].position = [10.0, 30.0];
        put_organization(&mut w, 0, [10.0, 30.0]);
        w.apply(1, build([10.0, 20.0])).unwrap();
        run_until(&mut w, 10.0, |w| !w.buildings.is_empty());
        run_until(&mut w, 10.0, |w| !w.units[0].course.path.is_empty());
        let unit = &w.units[0];
        assert_eq!(unit.course.path[0], [10.0, 20.0]);
        assert_eq!(unit.course.goal, Some([10.0, 20.0]));
    }

    #[test]
    fn engineers_cut_off_from_a_site_keep_off_the_ground_between() {
        let mut w = engineers();
        w.apply(1, build([10.0, 20.0])).unwrap();
        run_until(&mut w, 10.0, |w| !w.buildings.is_empty());
        let side = w.pathing.side as i32;
        for x in 0..side {
            for y in 12..14 {
                w.pathing.set_blocked(Tile::new(x, y));
            }
        }
        w.units[0].position = [10.0, 29.0];
        put_organization(&mut w, 0, [10.0, 29.0]);
        w.units[0].halt();
        for _ in 0..crate::testing::steps_in(5.0) {
            w.tick();
            let at = Tile::at(w.units[0].position);
            assert!(w.pathing.passable(at, tgmap::Domain::Land), "{at:?}");
        }
    }

    #[test]
    fn engineers_joining_a_filling_regiment_raise_its_site() {
        let mut w = engineers();
        let mut captain = w.units[0].clone();
        captain.fighter_mut().builds = Vec::new();
        captain.fighter_mut().repairs = Vec::new();
        let mut later = w.units[0].clone();
        later.awaited = true;
        w.units.push(captain);
        w.units.push(later);
        w.organizations[0].units = vec![2, 0, 3];
        w.organizations[0].leader = Some(0);
        w.apply(1, build([10.0, 16.0])).unwrap();
        run_until(&mut w, 10.0, |w| !w.buildings.is_empty());
        // The engineer still to come joins as the site goes up.
        w.arrive(0, 2);
        run_until(&mut w, 60.0, |w| !w.buildings[0].constructing);
    }

    #[test]
    fn a_member_walking_up_to_its_site_isnt_called_back_to_its_place() {
        let mut w = engineers();
        let mut engineer = w.units[0].clone();
        engineer.organization = 0;
        w.units.push(engineer);
        w.organizations[0].units.push(2);
        w.apply(1, build([10.0, 16.0])).unwrap();
        run_until(&mut w, 10.0, |w| !w.buildings.is_empty());
        // In reach already, its leader too with a walk to the site
        // longer than the regiment goes between looks.
        for (u, at) in [(0, [17.0, 9.0]), (2, [18.0, 10.0])] {
            w.units[u].fighter_mut().repairs[0].range = 1.0;
            w.units[u].position = at;
            w.units[u].previous = at;
            w.units[u].halt();
        }
        put_organization(&mut w, 0, [17.0, 9.0]);
        (w.units[0].mended, w.units[2].mended) = (None, None);
        w.organizations[0].task.at_work = false;
        run_until(&mut w, 5.0, |w| w.organizations[0].task.at_work);
        let stopped_at = w.sent_to(0);
        for _ in 0..crate::testing::steps_in(8.0) {
            w.tick();
            assert_eq!(w.sent_to(0), stopped_at, "sent again at {}", w.time);
        }
        assert!(w.units[0].mended.is_some() && w.units[2].mended.is_some());
    }

    #[test]
    fn only_members_with_the_regiment_work_on_its_site() {
        let mut w = engineers();
        for u in 2..5 {
            let mut engineer = w.units[0].clone();
            engineer.organization = 0;
            w.units.push(engineer);
            w.organizations[0].units.push(u);
        }
        w.apply(1, build([10.0, 16.0])).unwrap();
        run_until(&mut w, 10.0, |w| !w.buildings.is_empty());
        let away = 4;
        let hold = |w: &mut crate::World| {
            w.units[away].position = [36.0, 12.0];
            w.units[away].halt();
        };
        hold(&mut w);
        assert!(!w.with_organization(away));
        w.units[away].mended = None;
        let site = Some(crate::Target::Building(0));
        for _ in 0..crate::testing::steps_in(3.0) {
            hold(&mut w);
            w.tick();
            assert_ne!(w.units[away].target, site);
        }
        assert!(w.units[0].mended.is_some());
        // Back with it, it joins in.
        w.units[away].position = w.units[0].position;
        run_until(&mut w, 10.0, |w| w.units[away].mended.is_some());
    }

    #[test]
    fn queued_builds_go_up_one_after_another() {
        let mut w = engineers();
        let queued = |command| Command::Queued {
            command: Box::new(command),
        };
        w.apply(1, build([10.0, 20.0])).unwrap();
        w.apply(1, queued(build([20.0, 20.0]))).unwrap();
        assert_eq!(w.organizations[0].queue.len(), 1);
        run_until(&mut w, 20.0, |w| !w.buildings.is_empty());
        // The second waits on the first going up, not just being started.
        run(&mut w, 5.0);
        assert!(w.buildings[0].constructing && w.buildings.len() == 1);
        assert_eq!(w.stockpile(1), 400.0);
        run_until(&mut w, 60.0, |w| w.buildings.len() == 2);
        assert!(!w.buildings[0].constructing);
        assert!(near(w.buildings[1].position, [20.0, 20.0]));
        assert_eq!(w.stockpile(1), 300.0);
        assert!(w.organizations[0].queue.is_empty());
    }

    /// Seconds an engineer regiment, six engineers and a captain whose
    /// repairs take a second and recharge in one, takes over a
    /// 1250-health site, its engineers' recharges multiplied by
    /// `1 + recharge` and their heals added to by `heal`.
    fn raising_time(recharge: f32, heal: f32) -> f32 {
        let mut w = raising_world(recharge, heal);
        w.apply(1, build([10.0, 16.0])).unwrap();
        run_until(&mut w, 10.0, |w| !w.buildings.is_empty());
        let started = w.time;
        run_until(&mut w, 200.0, |w| !w.buildings[0].constructing);
        w.time - started
    }

    /// The regiment of [`raising_time`] with player 1's money to build.
    fn raising_world(recharge: f32, heal: f32) -> crate::World {
        let mut engineer = soldier(Vec::new());
        engineer.builds = vec![Id::from("bunker")];
        engineer.target = tgdata::Shape::Circle { radius: 1.0 };
        engineer.soft = engineer.target;
        engineer.repairs = vec![Repair {
            recharge: 1.0,
            lasts: 1.0,
            ..ability(&["constructable", "under_construction"], &[])
        }];
        let placed = |i: u32, template: &str, fighter| tgmap::Member {
            template: template.into(),
            fighter: Some(fighter),
            ..member(2 + i, [7.0 + i as f32, 10.0], 2.0)
        };
        let mut members: Vec<_> = (0..6)
            .map(|i| placed(i, "engineer", engineer.clone()))
            .collect();
        members.push(placed(6, "captain", soldier(Vec::new())));
        let regiment = tgmap::Organization {
            id: 1,
            owner: 1,
            members,
            formations: vec![tgmap::Formation {
                id: "line".into(),
                offsets: (0..7).map(|i| [i as f32 - 3.0, 0.0]).collect(),
                aggressive: false,
                organized: true,
                herding: false,
            }],
            template: "regiment".into(),
            primary: Some(6),
            operational_range: Some(34.0),
            control_range: Some(18.0),
            unpacks: None,
            ..truck()
        };
        let pathing = tgmap::Pathing::uniform(40, tgmap::Domain::Land);
        let rules = engineers().rules().clone();
        let mut w = crate::World::from_organizations_by(at_war(), pathing, rules, &[regiment]);
        w.rules
            .kinds
            .insert(Id::from("engineer"), kind(&["drilled"]));
        let drilled = tgdata::CombatEffect {
            recharge,
            heal,
            ..Default::default()
        };
        w.rules.combat_effects.insert(Id::from("drilled"), drilled);
        w.rules
            .buildable
            .get_mut(&Id::from("bunker"))
            .unwrap()
            .fighter
            .health = 1250.0;
        w.set_stockpile(1, 500.0);
        w
    }

    #[test]
    fn engineers_never_step_onto_the_site_they_raise() {
        let mut w = raising_world(0.0, 0.0);
        for u in &mut w.units {
            u.shape = Some(tgdata::Shape::Circle { radius: 0.35 });
        }
        // An AA bunker's shapes.
        let site = w.rules.buildable.get_mut(&Id::from("bunker")).unwrap();
        let (body, soft) = (
            tgdata::Shape::Circle { radius: 2.0 },
            tgdata::Shape::Circle { radius: 2.1 },
        );
        (site.fighter.soft, site.fighter.target) = (soft, soft);
        let o = site.obstacle.as_mut().unwrap();
        (o.shape, o.soft) = (body, soft);
        w.apply(1, build([10.0, 20.0])).unwrap();
        for _ in 0..(60.0 / w.step()) as usize {
            w.tick();
            let s = w.stranded();
            assert!(
                s.is_empty(),
                "t {} {s:?} at {:?}",
                w.time,
                w.units[0].position
            );
        }
        assert!(!w.buildings.is_empty());
    }

    #[test]
    fn six_engineers_raise_a_bunker_at_one_use_a_second_each() {
        // 30 health a second, after closing in; 48 with 3 more a use.
        let plain = raising_time(0.0, 0.0);
        assert!((41.0..45.0).contains(&plain), "{plain}");
        let more = raising_time(0.0, 3.0);
        assert!((25.0..29.0).contains(&more), "{more}");
        // Its recharge is as long as its use, so quicker makes no
        // difference and slower has it wait, looking again every so often.
        assert_eq!(raising_time(1.0, 0.0), plain);
        let slowed = raising_time(-0.5, 0.0);
        assert!((90.0..98.0).contains(&slowed), "{slowed}");
    }

    /// [`damaged_house`] with its engineer's repair a second long and its
    /// key point half-way through, one just started after another.
    fn hammering() -> crate::World {
        let mut w = damaged_house(50.0);
        let mut sets = crate::testing::plays(Vec::new());
        sets[0].lengths.insert("build1".into(), 1.0);
        sets[0].keys.insert("build1".into(), 0.5);
        for u in w.organizations[0].units.clone() {
            let template = w.units[u].template.clone();
            w.rules.animation_sets.insert(template, sets.clone());
            for repair in &mut w.units[u].fighter_mut().repairs {
                repair.animation = Some("build1".into());
                (repair.lasts, repair.recharge) = (1.0, 1.0);
            }
        }
        w.apply(1, repair()).unwrap();
        // Its regiment stopping as it gets there can cut its first short.
        run_until(&mut w, 40.0, |w| w.units[0].mended.is_some());
        run_until(&mut w, 2.0, |w| w.units[0].mending.is_some());
        w.units[0].mended = None;
        w
    }

    #[test]
    fn a_repair_heals_at_its_key_point_once_a_second() {
        let mut w = hammering();
        let (started, i) = w.units[0].mend_started.unwrap();
        let to_house = crate::heading(w.units[0].position, w.buildings[0].position).unwrap();
        assert_eq!(w.units[0].facing, to_house);
        run_until(&mut w, 1.0, |w| w.units[0].mended.is_some());
        assert_eq!(w.units[0].mended, Some((started + 0.5, i)));
        run_until(&mut w, 2.0, |w| {
            w.units[0].mended.unwrap().0 > started + 0.5
        });
        assert_eq!(w.units[0].mended, Some((started + 1.5, i)));
    }

    #[test]
    fn an_engineer_setting_off_before_the_key_point_loses_his_heal() {
        let mut w = hammering();
        let health = w.buildings[0].health;
        assert!(w.units[0].in_use(w.time));
        w.units[0].take(vec![[10.0, 2.0]], false);
        assert!(!w.units[0].in_use(w.time));
        w.organizations[0].task.mending = None;
        run(&mut w, 1.5);
        assert_eq!(w.buildings[0].health, health);
        assert!(w.units[0].mended.is_none());
    }

    #[test]
    fn a_building_whole_by_the_key_point_gets_nothing() {
        let mut w = hammering();
        w.buildings[0].health = 100.0;
        run(&mut w, 0.75);
        assert!(w.units[0].mended.is_none() && w.units[0].mending.is_none());
        // It's as ready as before that use.
        let (_, i) = w.units[0].mend_started.unwrap();
        assert!(w.units[0].mended_ago[i] > 1.5);
    }

    #[test]
    fn a_side_that_cant_pay_on_arrival_is_told_and_nothing_goes_up() {
        let mut w = engineers();
        w.set_stockpile(1, 50.0);
        w.apply(1, build([10.0, 20.0])).unwrap();
        run(&mut w, 1.0);
        assert!(w.buildings.is_empty());
        assert_eq!(w.organizations[0].task.build, None::<Build>);
        let told = Notice::CannotAfford {
            player: 1,
            organization: 0,
            template: Id::from("bunker"),
        };
        assert!(w.notices.contains(&told));
        assert_eq!(w.stockpile(1), 50.0);
    }

    #[test]
    fn sites_cancel_for_their_whole_cost_and_finished_buildings_dont() {
        let mut w = engineers();
        w.apply(1, build([10.0, 20.0])).unwrap();
        run(&mut w, 1.0);
        assert_eq!(w.stockpile(1), 400.0);
        let cancel = Command::CancelConstruction { building: 0 };
        assert_eq!(w.check(2, &cancel), Err(Refused::NotYours));
        w.apply(1, cancel.clone()).unwrap();
        assert!(matches!(w.buildings[0].state, State::Sold(_)));
        assert_eq!(w.stockpile(1), 500.0);
        w.tick();
        assert_eq!(w.organizations[0].task.mending, None);
        let w = with_buildings(engineers(), &[building(9, 1, [10.0, 20.0])]);
        assert_eq!(w.check(1, &cancel), Err(Refused::Unable));
    }

    /// [`engineers`] with player 1's repairable house at 10,25, at
    /// `health`.
    fn damaged_house(health: f32) -> crate::World {
        let mut w = with_buildings(engineers(), &[building(9, 1, [10.0, 25.0])]);
        w.buildings[0].fighter.flags.push(Id::from("constructable"));
        w.buildings[0].health = health;
        w
    }

    /// Has player 1's engineers repair the house.
    fn repair() -> Command {
        Command::Repair {
            organization: 0,
            piece: Piece::Building(0),
        }
    }

    #[test]
    fn each_repair_notes_what_it_gave_back_and_no_more_than_was_missing() {
        let mut w = damaged_house(80.0);
        w.apply(1, repair()).unwrap();
        let mut heals = Vec::new();
        let mut seen = 0;
        for _ in 0..240 {
            w.tick();
            for d in w.dealt().iter().filter(|d| d.number > seen) {
                assert_eq!(
                    (d.to, d.what.clone()),
                    (Target::Building(0), crate::Dealing::Heal)
                );
                assert!(matches!(d.by, Some(Target::Unit(_))));
                heals.push(d.amount);
            }
            seen = w.dealt().last().map_or(seen, |d| d.number);
        }
        assert_eq!(w.buildings[0].health, 100.0);
        assert!(heals.len() > 1, "{heals:?}");
        assert!((heals.iter().sum::<f32>() - 20.0).abs() < 1e-3, "{heals:?}");
    }

    #[test]
    fn a_disabled_building_comes_back_into_use_once_repaired_enough() {
        let mut w = damaged_house(0.0);
        w.rules.restore_health = 0.51;
        w.buildings[0].state = State::Disabled;
        w.apply(1, repair()).unwrap();
        run_until(&mut w, 60.0, |w| w.buildings[0].standing());
        // At the first repair that takes it to its share.
        let most = w.dealt().iter().map(|d| d.amount).fold(0.0, f32::max);
        let health = w.buildings[0].health;
        assert!((51.0..51.0 + most).contains(&health), "{health}");
    }

    #[test]
    fn a_disabled_building_heals_itself_back_into_use_while_not_under_siege() {
        // `combat#disabled-recovery`'s village.
        let mut village = building(9, 1, [10.0, 25.0]);
        village.fighter.health = 500.0;
        village.health = 0.0;
        let mut w = with_buildings(engineers(), &[village]);
        w.rules.restore_health = 0.51;
        w.rules.regrowths.insert(Id::from("house"), 5.0);
        assert_eq!(w.buildings[0].state, State::Disabled);
        w.buildings[0].besieged = Some(w.time + 10.0);
        run(&mut w, 9.0);
        assert_eq!(w.buildings[0].health, 0.0);
        w.buildings[0].besieged = None;
        run_until(&mut w, 60.0, |w| w.buildings[0].health >= 250.0);
        assert_eq!(w.buildings[0].state, State::Disabled);
        run(&mut w, 1.0);
        assert_eq!(w.buildings[0].health, 255.0);
        assert!(w.buildings[0].standing());
        run(&mut w, 60.0);
        assert_eq!(w.buildings[0].health, 500.0);
        // Its owner's told however it was healed.
        let told = |n: &&Notice| matches!(n, Notice::Mended { .. });
        assert_eq!(w.notices.iter().filter(told).count(), 1);
    }

    #[test]
    fn damaged_buildings_are_repaired_to_full_health() {
        let mut w = damaged_house(100.0);
        // Nothing to mend yet.
        assert_eq!(w.check(1, &repair()), Err(Refused::Unable));
        w.buildings[0].health = 80.0;
        w.apply(1, repair()).unwrap();
        run(&mut w, 20.0);
        assert_eq!(w.buildings[0].health, 100.0);
        assert!(w.notices.contains(&Notice::Mended {
            player: 1,
            building: 0
        }));
        assert_eq!(w.organizations[0].task.mending, None);
        // Neither an enemy's nor what can't be repaired.
        w.buildings[0].health = 80.0;
        w.buildings[0].owner = 2;
        assert_eq!(w.check(1, &repair()), Err(Refused::Unable));
        w.buildings[0].owner = 1;
        w.buildings[0].fighter.flags.pop();
        assert_eq!(w.check(1, &repair()), Err(Refused::Unable));
    }

    /// Player 1's engineers sent to a damaged house of player 2's, who is
    /// neutral to them, until they're standing by it.
    fn standing_by() -> crate::World {
        let mut w = damaged_house(80.0);
        for (side, other) in [(0, 1), (1, 0)] {
            w.sides.players[side].relations[other] = crate::Relation::Neutral;
        }
        w.buildings[0].owner = 2;
        w.apply(1, repair()).unwrap();
        run_until(&mut w, 40.0, |w| w.organizations[0].task.at_work);
        run(&mut w, 5.0);
        w
    }

    #[test]
    fn engineers_stand_by_a_neutrals_damaged_building_without_mending_it() {
        // `construction#repair-neutral`
        let mut w = standing_by();
        assert_eq!(w.organizations[0].task.mending, Some(Piece::Building(0)));
        assert_eq!(w.activity(0), "mind_repairing");
        let stood = w.units[0].position;
        assert!(!near(stood, [10.0, 10.0]), "it closed in");
        run(&mut w, 10.0);
        assert_eq!(w.units[0].position, stood);
        assert_eq!(w.units[0].mended, None);
        assert_eq!(w.buildings[0].health, 80.0);
    }

    #[test]
    fn engineers_standing_by_mend_a_building_once_its_their_sides() {
        // `construction#repair-neutral`
        let mut w = standing_by();
        w.buildings[0].owner = 1;
        run(&mut w, 30.0);
        assert_eq!(w.buildings[0].health, 100.0);
        assert_eq!(w.organizations[0].task.mending, None);
    }

    #[test]
    fn a_repair_stands_but_heals_nothing_once_the_building_is_a_neutrals() {
        // `construction#repair-ends`
        let mut w = damaged_house(20.0);
        w.apply(1, repair()).unwrap();
        run_until(&mut w, 40.0, |w| w.buildings[0].health > 20.0);
        let mut to_neutral = |a: usize, b: usize| {
            w.sides.players[a].relations[b] = crate::Relation::Neutral;
        };
        to_neutral(0, 1);
        to_neutral(1, 0);
        w.buildings[0].owner = 2;
        let health = w.buildings[0].health;
        run(&mut w, 10.0);
        assert_eq!(w.buildings[0].health, health);
        assert_eq!(w.organizations[0].task.mending, Some(Piece::Building(0)));
    }

    #[test]
    fn a_captain_walks_up_to_a_building_its_engineers_stand_by() {
        // `construction#repair-neutral`
        let mut w = standing_by();
        let mut captain = w.units[0].clone();
        captain.fighter_mut().repairs.clear();
        w.units.push(captain);
        w.organizations[0].units.push(2);
        let gap = |w: &crate::World, u| w.gap(Target::Unit(u), Target::Building(0)).unwrap();
        let was = gap(&w, 2);
        let stood = w.units[0].position;
        run(&mut w, 15.0);
        assert!(gap(&w, 2) < was, "{} from {was}", gap(&w, 2));
        assert_eq!(w.units[0].position, stood);
        assert_eq!(w.buildings[0].health, 80.0);
    }

    #[test]
    fn an_engineer_reads_moving_on_its_way_then_repairing_and_not_engaged() {
        let mut w = damaged_house(20.0);
        assert_eq!(w.unit_activity(0), "mind_resting");
        w.apply(1, repair()).unwrap();
        run(&mut w, 0.5);
        assert_eq!(w.unit_activity(0), "mind_moving");
        run_until(&mut w, 40.0, |w| w.unit_activity(0) == "mind_repairing");
        assert!(!w.stance_states(0).contains(&"mind_engaged"));
    }

    #[test]
    fn an_engineer_back_at_work_after_a_fight_no_longer_idles_to_attack() {
        let mut w = damaged_house(20.0);
        w.apply(1, repair()).unwrap();
        run_until(&mut w, 40.0, |w| w.unit_activity(0) == "mind_repairing");
        // As a shot at an enemy who's since gone leaves him.
        w.units[0].fired_in_fight = true;
        run_until(&mut w, 5.0, |w| !w.units[0].fired_in_fight);
        assert_eq!(w.units[0].target, Some(Target::Building(0)));
    }

    #[test]
    fn a_repair_out_of_reach_is_given_up() {
        let mut w = damaged_house(80.0);
        // A wall right across the map between them.
        for x in 0..w.pathing.side as i32 {
            w.pathing.set_blocked(tgmap::Tile::new(x, 6));
        }
        w.apply(1, repair()).unwrap();
        run(&mut w, 20.0);
        assert_eq!(w.organizations[0].task.mending, None);
        assert_eq!(w.buildings[0].health, 80.0);
    }

    #[test]
    fn engineers_dont_work_on_a_building_in_reach_but_cut_off_from_their_zone() {
        // `construction#closing-in-reach`: near enough, but the ground
        // closed right across the map keeps the house out of their
        // control zone.
        let mut w = damaged_house(80.0);
        for x in 0..w.pathing.side as i32 {
            w.pathing.close(Tile::new(x, 8));
        }
        w.units[0].position = [10.0, 15.0];
        put_organization(&mut w, 0, [10.0, 15.0]);
        w.apply(1, repair()).unwrap();
        assert!(w.within_work_reach(0, Piece::Building(0)));
        for _ in 0..crate::testing::steps_in(3.0) {
            w.tick();
            assert_ne!(w.units[0].target, Some(Target::Building(0)));
        }
        assert_eq!(w.organizations[0].task.mending, None);
        assert_eq!(w.buildings[0].health, 80.0);
    }

    #[test]
    fn a_repair_is_kept_by_engineers_pulled_off_their_way() {
        let mut w = damaged_house(80.0);
        w.apply(1, repair()).unwrap();
        run(&mut w, 0.5);
        // Pulled well off, as by a fight, while it's still sent where it was.
        let u = w.organizations[0].units[0];
        w.units[u].position = [10.0, 2.0];
        w.units[u].halt();
        run(&mut w, 30.0);
        assert_eq!(w.buildings[0].health, 100.0);
    }

    #[test]
    fn finished_buildings_arent_repaired_while_their_side_is_short() {
        let mut w = damaged_house(80.0);
        w.apply(1, repair()).unwrap();
        w.treasuries.get_mut(&1).unwrap().shortage = Some(10.0);
        w.construct();
        assert_eq!(w.organizations[0].task.mending, None);
    }

    #[test]
    fn sites_dont_fire() {
        let mut w = engineers();
        let mut site = w.rules.buildable[&Id::from("bunker")].clone();
        site.fighter.weapons.push(rifle(40.0, 10.0));
        w.rules.buildable.insert(Id::from("bunker"), site);
        w.apply(1, build([10.0, 20.0])).unwrap();
        w.tick();
        w.buildings[0].awake = true;
        w.buildings[0].noticed.push(Piece::Organization(1));
        run(&mut w, 3.0);
        assert_eq!(w.units[1].health, 100.0);
    }

    #[test]
    fn a_repair_order_on_an_abandoned_site_finishes_it_at_no_further_cost() {
        let mut w = engineers();
        w.apply(1, build([10.0, 20.0])).unwrap();
        run_until(&mut w, 10.0, |w| !w.buildings.is_empty());
        run(&mut w, 2.0);
        w.apply(1, Command::Stop { organization: 0 }).unwrap();
        run(&mut w, 1.0);
        let (health, money) = (w.buildings[0].health, w.stockpile(1));
        run(&mut w, 5.0);
        assert_eq!(w.buildings[0].health, health, "abandoned");
        assert!(w.buildings[0].constructing);
        w.apply(1, repair()).unwrap();
        run_until(&mut w, 120.0, |w| !w.buildings[0].constructing);
        assert_eq!(w.stockpile(1), money);
    }
}
